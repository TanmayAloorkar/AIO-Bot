//! The Scheduling category of the Utility panel. Ids are `ut:sc:<inner>` (see `SId`).

use super::commands as sc;
use super::store;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::panel::flows::{modal_values, outcome_of};
use crate::reply::Tone;
use crate::utility::panel::{back, channel_row, pick_row, picked, respond, single, UtId};
use crate::{Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ComponentInteraction, CreateActionRow, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateInteractionResponseFollowup, CreateModal, InputTextStyle,
    MessageFlags, ModalInteraction,
};

/// The lists in the Scheduling category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SKind {
    Autos,
    Birthdays,
    Quiet,
    Polls,
    Reminders,
}

impl SKind {
    fn token(self) -> &'static str {
        match self {
            SKind::Autos => "a",
            SKind::Birthdays => "b",
            SKind::Quiet => "q",
            SKind::Polls => "p",
            SKind::Reminders => "r",
        }
    }

    fn from_token(t: &str) -> Option<Self> {
        Some(match t {
            "a" => SKind::Autos,
            "b" => SKind::Birthdays,
            "q" => SKind::Quiet,
            "p" => SKind::Polls,
            "r" => SKind::Reminders,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SId {
    Home,
    List(SKind),
    /// Remove / end / cancel the picked item.
    Del(SKind),
    /// Birthday announcements or quiet hours on / off.
    Toggle(SKind),
    /// Opens the pop-up for a list without a channel pick.
    Add(SKind),
    /// A channel pick: Autos and Polls open a pop-up, Birthdays sets the announcement channel.
    Channel(SKind),
    /// Removes the member's own birthday.
    RemoveMine,
    /// A pop-up's own id; the number is the picked channel (0 when there is none).
    Modal(SKind, i64),
}

impl SId {
    pub fn encode(self) -> String {
        match self {
            SId::Home => "h".into(),
            SId::List(k) => format!("l:{}", k.token()),
            SId::Del(k) => format!("d:{}", k.token()),
            SId::Toggle(k) => format!("t:{}", k.token()),
            SId::Add(k) => format!("a:{}", k.token()),
            SId::Channel(k) => format!("c:{}", k.token()),
            SId::RemoveMine => "rm".into(),
            SId::Modal(k, c) => format!("m:{}:{c}", k.token()),
        }
    }

    pub fn decode(s: &str) -> Option<Self> {
        let mut it = s.split(':');
        let head = it.next()?;
        let kind = || it.clone().next().and_then(SKind::from_token);
        Some(match head {
            "h" => SId::Home,
            "rm" => SId::RemoveMine,
            "l" => SId::List(kind()?),
            "d" => SId::Del(kind()?),
            "t" => SId::Toggle(kind()?),
            "a" => SId::Add(kind()?),
            "c" => SId::Channel(kind()?),
            "m" => {
                let mut it = it;
                let k = SKind::from_token(it.next()?)?;
                SId::Modal(k, it.next()?.parse().ok()?)
            }
            _ => return None,
        })
    }

    pub fn ut(self) -> String {
        UtId::Sched(self).encode()
    }
}

type Views = (CreateEmbed, Vec<CreateActionRow>);

fn sbtn(id: SId, label: &str, style: ButtonStyle) -> serenity::CreateButton {
    serenity::CreateButton::new(id.ut()).label(label).style(style)
}

fn sback(to: SId) -> serenity::CreateButton {
    sbtn(to, "← Back", ButtonStyle::Secondary)
}

fn spick(id: SId, placeholder: &str, opts: &[(String, String)]) -> Option<CreateActionRow> {
    // pick_row encodes a `UtId`; schedule ids ride in `UtId::Sched`.
    pick_row(UtId::Sched(id), placeholder, opts)
}

pub fn home() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Members.colour())
        .title("⏰ Scheduling")
        .description("Timed things. Everything here can also be done with slash commands; the dashboard has every option.")
        .field("For everyone", "**Birthdays** — set yours, see who's next\n**My reminders** — see and cancel what you asked to be reminded of", false)
        .field("Staff (Manage Server)", "**Auto messages** — posts on a schedule\n**Quiet hours** — hold scheduled posts overnight\n**Polls** — start and end polls", false);
    let p = ButtonStyle::Primary;
    let s = ButtonStyle::Secondary;
    (
        e,
        vec![
            CreateActionRow::Buttons(vec![sbtn(SId::List(SKind::Birthdays), "Birthdays", p), sbtn(SId::List(SKind::Reminders), "My reminders", p)]),
            CreateActionRow::Buttons(vec![sbtn(SId::List(SKind::Autos), "Auto messages", s), sbtn(SId::List(SKind::Quiet), "Quiet hours", s), sbtn(SId::List(SKind::Polls), "Polls", s), back(UtId::Home)]),
        ],
    )
}

async fn view(inv: &Invoker<'_>, k: SKind) -> Result<Views, Error> {
    let gid = inv.guild_id.get() as i64;
    let db = &inv.data.db;
    let mut rows: Vec<CreateActionRow> = vec![];
    let embed = match k {
        SKind::Autos => {
            let e = sc::autos_view(inv).await?;
            rows.push(channel_row(UtId::Sched(SId::Channel(k)), "Add an auto message in…"));
            let opts: Vec<(String, String)> = store::auto_messages(db, gid).await?.into_iter().map(|a| (a.id.to_string(), a.name)).collect();
            rows.extend(spick(SId::Del(k), "Remove one…", &opts));
            e
        }
        SKind::Birthdays => {
            let e = sc::birthdays_next_view(inv).await?;
            rows.push(CreateActionRow::Buttons(vec![sbtn(SId::Add(k), "Set mine", ButtonStyle::Primary), sbtn(SId::RemoveMine, "Remove mine", ButtonStyle::Secondary)]));
            if require_manage_server(inv).await.is_ok() {
                let s = store::settings(db, gid).await?;
                rows.push(CreateActionRow::Buttons(vec![sbtn(SId::Toggle(k), if s.birthday_enabled { "Turn announcements off" } else { "Turn announcements on" }, ButtonStyle::Secondary)]));
                rows.push(channel_row(UtId::Sched(SId::Channel(k)), "Announce birthdays in…"));
            }
            e
        }
        SKind::Quiet => {
            let e = sc::time_view(inv).await?;
            let s = store::settings(db, gid).await?;
            rows.push(CreateActionRow::Buttons(vec![
                sbtn(SId::Add(k), "Set window and offset", ButtonStyle::Primary),
                sbtn(SId::Toggle(k), if s.quiet_enabled { "Turn off" } else { "Turn on" }, ButtonStyle::Secondary),
            ]));
            e
        }
        SKind::Polls => {
            let e = sc::polls_view(inv).await?;
            rows.push(channel_row(UtId::Sched(SId::Channel(k)), "Start a poll in…"));
            let opts: Vec<(String, String)> = store::open_polls(db, gid).await?.into_iter().map(|p| (p.id.to_string(), format!("{}: {}", p.id, p.question))).collect();
            rows.extend(spick(SId::Del(k), "End a poll now…", &opts));
            e
        }
        SKind::Reminders => {
            let e = sc::reminders_view(inv).await?;
            rows.push(CreateActionRow::Buttons(vec![sbtn(SId::Add(k), "Set a reminder", ButtonStyle::Primary)]));
            let opts: Vec<(String, String)> = store::reminders_of(db, gid, inv.user.id.get() as i64).await?.into_iter().map(|r| (r.id.to_string(), format!("{}: {}", r.id, r.text))).collect();
            rows.extend(spick(SId::Del(k), "Cancel one…", &opts));
            e
        }
    };
    rows.push(CreateActionRow::Buttons(vec![sback(SId::Home)]));
    Ok((embed, rows))
}

fn input(id: &str, label: &str, style: InputTextStyle, max: u16, required: bool) -> CreateActionRow {
    CreateActionRow::InputText(CreateInputText::new(style, label, id).max_length(max).required(required))
}

/// The pop-up a button opens; its own id carries the picked channel (0 when there is none).
fn modal_for(id: SId, channel: i64) -> Option<CreateModal> {
    let short = InputTextStyle::Short;
    let para = InputTextStyle::Paragraph;
    let (k, title, rows) = match id {
        SId::Add(SKind::Birthdays) => (SKind::Birthdays, "Your birthday", vec![input("a", "Day (1-31)", short, 2, true), input("b", "Month (1-12)", short, 2, true)]),
        SId::Add(SKind::Quiet) => (
            SKind::Quiet,
            "Quiet hours",
            vec![input("a", "From, like 23:00 (server time)", short, 5, true), input("b", "Until, like 08:00", short, 5, true), input("c", "UTC offset in minutes (empty = keep)", short, 5, false)],
        ),
        SId::Add(SKind::Reminders) => (SKind::Reminders, "Remind me", vec![input("a", "In how long (30m, 2h30m, 3d)", short, 16, true), input("b", "What to remind you of", para, 500, true)]),
        SId::Channel(SKind::Autos) => (
            SKind::Autos,
            "Auto message",
            vec![input("a", "Name (lowercase letters, digits, - _)", short, 32, true), input("b", "Every N minutes, or a daily time like 09:30", short, 8, true), input("c", "Message", para, 2000, true)],
        ),
        SId::Channel(SKind::Polls) => (
            SKind::Polls,
            "Start a poll",
            vec![
                input("a", "Question", short, 256, true),
                input("b", "Options, one per line (2 to 10)", para, 1200, true),
                input("c", "Kind: single, multiple or ranked", short, 8, false),
                input("d", "Ends after (3h, 2d; empty = never)", short, 16, false),
                input("e", "Anonymous? yes or no", short, 3, false),
            ],
        ),
        _ => return None,
    };
    Some(CreateModal::new(SId::Modal(k, channel).ut(), title).components(rows))
}

/// Parses a "yes"/"no" pop-up answer; empty is no.
pub fn yes(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "yes" | "y" | "true" | "on")
}

/// The auto message schedule typed in the pop-up: a daily time has a colon, otherwise it is minutes.
pub fn schedule_of(s: &str) -> (&'static str, String) {
    let t = s.trim();
    (if t.contains(':') { "daily" } else { "every" }, t.to_string())
}

pub async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: SId) -> Result<(), Error> {
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    let eph = ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL));
    let first = picked(ci).into_iter().next().unwrap_or_default();
    // Pop-ups: the staff-only ones check first.
    if let SId::Add(_) | SId::Channel(SKind::Autos | SKind::Polls) = id {
        let needs_staff = !matches!(id, SId::Add(SKind::Birthdays | SKind::Reminders));
        let gate = if needs_staff { require_manage_server(&inv).await } else { Ok(()) };
        let r = match gate {
            Ok(()) => CreateInteractionResponse::Modal(modal_for(id, first.parse().unwrap_or(0)).ok_or_else(|| UserError("This button is out of date.".into()))?),
            Err(e) => single(outcome_of(id, false, Err(e))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    // Poll end edits a Discord message: answer after a deferral.
    if id == SId::Del(SKind::Polls) {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = match first.parse::<i64>() {
            Ok(p) => sc::poll_end_core(&inv, p).await,
            Err(_) => Err(UserError("Pick a poll.".into()).into()),
        };
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of(id, false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    let res: Result<Views, Error> = async {
        match id {
            SId::Home => Ok(home()),
            SId::List(k) => {
                if !matches!(k, SKind::Birthdays | SKind::Reminders) {
                    require_manage_server(&inv).await?;
                }
                view(&inv, k).await
            }
            SId::Del(k) => {
                let target = first.parse::<i64>().map_err(|_| UserError("Pick one.".into()))?;
                match k {
                    SKind::Autos => {
                        let a = store::get_auto(&inv.data.db, inv.guild_id.get() as i64, target).await?.ok_or_else(|| UserError("That auto message no longer exists.".into()))?;
                        let _ = sc::auto_delete_core(&inv, &a.name).await?;
                    }
                    SKind::Reminders => drop(sc::reminder_cancel_core(&inv, target).await?),
                    _ => return Err(UserError("This button is out of date.".into()).into()),
                }
                view(&inv, k).await
            }
            SId::Toggle(SKind::Birthdays) => {
                let s = store::settings(&inv.data.db, inv.guild_id.get() as i64).await?;
                let _ = sc::birthday_settings_core(&inv, Some(!s.birthday_enabled), None, None, None, None).await?;
                view(&inv, SKind::Birthdays).await
            }
            SId::Toggle(SKind::Quiet) => {
                let _ = sc::quiet_toggle_core(&inv).await?;
                view(&inv, SKind::Quiet).await
            }
            SId::Channel(SKind::Birthdays) => {
                let c = first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?;
                let _ = sc::birthday_settings_core(&inv, None, Some(c), None, None, None).await?;
                view(&inv, SKind::Birthdays).await
            }
            SId::RemoveMine => {
                let _ = sc::birthday_remove_core(&inv).await?;
                view(&inv, SKind::Birthdays).await
            }
            _ => Err(UserError("This button is out of date. Open the panel again.".into()).into()),
        }
    }
    .await;
    let r = match res {
        Ok(v) => respond(eph, v),
        Err(e) => single(outcome_of(id, false, Err(e))),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

pub async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction, id: SId) -> Result<(), Error> {
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let v = modal_values(mi);
    let get = |i: usize| v.get(i).map(|x| x.trim().to_string()).unwrap_or_default();
    let res: Result<CreateEmbed, Error> = async {
        match id {
            SId::Modal(SKind::Birthdays, _) => {
                let (d, m) = (get(0).parse::<i16>(), get(1).parse::<i16>());
                match (d, m) {
                    (Ok(d), Ok(m)) => sc::birthday_set_core(&inv, m, d).await,
                    _ => Err(UserError("Give the day and the month as numbers, like 14 and 3.".into()).into()),
                }
            }
            SId::Modal(SKind::Quiet, _) => {
                // Check everything first, so a bad window doesn't leave the offset changed.
                let offset = if get(2).is_empty() { None } else { Some(get(2).parse::<i32>().map_err(|_| UserError("The UTC offset is a number of minutes, like 330 or -300.".into()))?) };
                if offset.is_some_and(|o| !crate::utility::schedule::logic::valid_offset(o)) {
                    return Err(UserError("The UTC offset is between -720 and +840 minutes.".into()).into());
                }
                if crate::utility::schedule::logic::parse_hhmm(&get(0))? == crate::utility::schedule::logic::parse_hhmm(&get(1))? {
                    return Err(UserError("Quiet hours need different start and end times.".into()).into());
                }
                if let Some(o) = offset {
                    let _ = sc::timezone_core(&inv, o).await?;
                }
                sc::quiet_set_core(&inv, &get(0), &get(1)).await
            }
            SId::Modal(SKind::Reminders, _) => sc::remind_core(&inv, mi.channel_id.get() as i64, &get(0), &v.get(1).cloned().unwrap_or_default()).await,
            SId::Modal(SKind::Autos, ch) => {
                let (kind, value) = schedule_of(&get(1));
                // An existing name keeps its embed, title and other options; only the channel, schedule and text change.
                let old = crate::utility::schedule::store::auto_by_name(&inv.data.db, inv.guild_id.get() as i64, &get(0).to_lowercase()).await?;
                let (embed, title, delete_previous, quiet) = old.map_or((false, String::new(), false, true), |o| (o.embed, o.title, o.delete_previous, o.quiet));
                sc::auto_save_core(&inv, 0, &get(0), ch, kind, &value, v.get(2).map_or("", |s| s.as_str()), embed, &title, delete_previous, quiet).await
            }
            SId::Modal(SKind::Polls, ch) => {
                let kind = match get(2).to_lowercase().as_str() {
                    "" | "single" => "single",
                    "multiple" => "multiple",
                    "ranked" => "ranked",
                    _ => return Err(UserError("The kind is single, multiple or ranked.".into()).into()),
                };
                let minutes = if get(3).is_empty() { None } else { Some(crate::duration::parse_duration(&get(3))?.num_minutes()) };
                sc::poll_create_core(&inv, ch, &get(0), v.get(1).map_or("", |s| s.as_str()), kind, yes(&get(4)), minutes).await
            }
            _ => Err(UserError("This pop-up is out of date.".into()).into()),
        }
    }
    .await;
    let e = outcome_of(id, false, res);
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(e).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(rows: &[CreateActionRow]) -> Vec<String> {
        let v = serde_json::to_value(rows).unwrap();
        v.as_array().unwrap().iter().flat_map(|r| r["components"].as_array().unwrap().clone()).filter_map(|c| c["custom_id"].as_str().map(String::from)).collect()
    }

    #[test]
    fn ids_roundtrip() {
        use SKind::*;
        let mut all = vec![SId::Home, SId::RemoveMine];
        for k in [Autos, Birthdays, Quiet, Polls, Reminders] {
            all.extend([SId::List(k), SId::Del(k), SId::Toggle(k), SId::Add(k), SId::Channel(k), SId::Modal(k, 0), SId::Modal(k, 1_234_567_890_123_456_789)]);
        }
        for id in all {
            assert_eq!(SId::decode(&id.encode()), Some(id), "{}", id.encode());
            assert!(UtId::Sched(id).encode().len() <= 100, "{}", UtId::Sched(id).encode());
            assert_eq!(UtId::decode(&UtId::Sched(id).encode()), Some(UtId::Sched(id)));
        }
        assert_eq!(SId::decode("zz"), None);
        assert_eq!(SId::decode("l:z"), None);
        assert_eq!(SId::decode("m:a"), None);
    }

    #[test]
    fn home_links_every_list() {
        let got = ids(&home().1);
        for k in [SKind::Autos, SKind::Birthdays, SKind::Quiet, SKind::Polls, SKind::Reminders] {
            assert!(got.contains(&SId::List(k).ut()), "{got:?}");
        }
        assert!(got.contains(&UtId::Home.encode()));
    }

    #[test]
    fn modals_exist_where_buttons_open_them() {
        for id in [SId::Add(SKind::Birthdays), SId::Add(SKind::Quiet), SId::Add(SKind::Reminders), SId::Channel(SKind::Autos), SId::Channel(SKind::Polls)] {
            assert!(modal_for(id, 7).is_some(), "{id:?}");
        }
        assert!(modal_for(SId::Home, 0).is_none() && modal_for(SId::Channel(SKind::Birthdays), 0).is_none());
        let v = serde_json::to_value(modal_for(SId::Channel(SKind::Polls), 42).unwrap()).unwrap();
        assert_eq!(v["custom_id"], SId::Modal(SKind::Polls, 42).ut());
        assert_eq!(v["components"].as_array().unwrap().len(), 5, "Discord allows at most five fields");
    }

    #[test]
    fn pop_up_answers_parse() {
        assert!(yes(" Yes ") && yes("on") && !yes("") && !yes("no"));
        assert_eq!(schedule_of(" 09:30 "), ("daily", "09:30".to_string()));
        assert_eq!(schedule_of("360"), ("every", "360".to_string()));
    }
}
