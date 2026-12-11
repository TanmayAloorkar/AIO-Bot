//! Staff tools settings (spec §9), shared by `/config staff` and the Staff → Settings panel page. Manage Server only.
use super::ids::{SettingKey, ToggleKey};
use super::logic::{parse_standby_commands, standby_settings_locked, toggle_check};
use super::{status, store};
use crate::invoker::Invoker;
use crate::moderation::commands::config_core::role_mentions;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::{Error, UserError};
use poise::serenity_prelude::CreateEmbed;

/// Longest Standby the panel or command may allow: one day.
pub const STANDBY_MAX_CAP_MINS: i64 = 24 * 60;
/// Longest appeal cooldown: one year.
pub const COOLDOWN_CAP_DAYS: i64 = 365;

fn chan(c: Option<i64>) -> String {
    c.map_or("not set".into(), |c| format!("<#{c}>"))
}

fn on_off(b: bool) -> String {
    if b { "on".into() } else { "off".into() }
}

/// Every staff setting, one line each.
pub fn view_embed(s: &store::StaffSettings) -> CreateEmbed {
    reply::done(
        Tone::Config,
        "🧑‍💼 Staff settings",
        &[
            ("Modmail", on_off(s.modmail_enabled)),
            ("Appeals", on_off(s.appeals_enabled)),
            ("Modmail channel", chan(s.modmail_channel)),
            ("Ticket category", chan(s.ticket_category)),
            ("Staff channel", chan(s.staff_channel)),
            ("Modmail roles", role_mentions(&s.modmail_roles)),
            ("Sub-staff roles", role_mentions(&s.substaff_roles)),
            ("Standby role", s.standby_role.map_or("not set".into(), |r| format!("<@&{r}>"))),
            ("Standby commands", if s.standby_commands.is_empty() { "none".into() } else { s.standby_commands.join(", ") }),
            ("Standby max", format!("{} min", s.standby_max_mins)),
            ("Appeal cooldown", format!("{} days", s.appeal_cooldown_days)),
        ],
        None,
    )
}

/// Loads the settings, applies `change`, saves, and replies with the full summary.
async fn update<F>(inv: &Invoker<'_>, change: F) -> Result<(CreateEmbed, store::StaffSettings), Error>
where
    F: FnOnce(&mut store::StaffSettings) -> Result<(), String>,
{
    require_manage_server(inv).await?;
    let mut s = store::get_settings(&inv.data.db, inv.guild_id.get() as i64).await?;
    change(&mut s).map_err(UserError)?;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok((view_embed(&s), s))
}

pub async fn view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    Ok(view_embed(&store::get_settings(&inv.data.db, inv.guild_id.get() as i64).await?))
}

/// A board in the old staff channel would be orphaned: forget it only when the channel really changes.
pub fn board_reset(old: Option<i64>, new: Option<i64>) -> bool {
    old != new
}

/// Sets (or clears) one channel. Setting the staff channel posts the status board there.
pub async fn set_channel(inv: &Invoker<'_>, key: SettingKey, id: Option<i64>) -> Result<CreateEmbed, Error> {
    let mut reset = false;
    let (e, _) = update(inv, |s| {
        match key {
            SettingKey::ModmailChannel => s.modmail_channel = id,
            SettingKey::TicketCategory => s.ticket_category = id,
            SettingKey::StaffChannel => {
                reset = board_reset(s.staff_channel, id);
                s.staff_channel = id
            }
            _ => return Err("That setting is not a channel.".into()),
        }
        // Modmail and appeals can't stay on without their channels.
        if toggle_check(s, true).is_err() {
            s.modmail_enabled = false;
            s.appeals_enabled = false;
        }
        Ok(())
    })
    .await?;
    if reset {
        store::set_board_message(&inv.data.db, inv.guild_id.get() as i64, None).await?;
        status::refresh_board(inv.ctx, inv.data, inv.guild_id).await;
    }
    Ok(e)
}

/// How a role list changes.
pub enum RoleChange {
    Set(Vec<i64>),
    Add(i64),
    Remove(i64),
    Clear,
}

async fn locked(inv: &Invoker<'_>) -> Result<(), Error> {
    let n = store::active_sessions(&inv.data.db, inv.guild_id.get() as i64).await?.len();
    standby_settings_locked(n).map_err(|e| UserError(e.into()).into())
}

/// Changes the modmail or sub-staff role list.
pub async fn set_roles(inv: &Invoker<'_>, key: SettingKey, change: RoleChange) -> Result<CreateEmbed, Error> {
    if key == SettingKey::SubstaffRoles {
        locked(inv).await?;
    }
    Ok(update(inv, |s| {
        let list = match key {
            SettingKey::ModmailRoles => &mut s.modmail_roles,
            SettingKey::SubstaffRoles => &mut s.substaff_roles,
            _ => return Err("That setting is not a role list.".into()),
        };
        match change {
            RoleChange::Set(v) => *list = v,
            RoleChange::Add(r) if !list.contains(&r) => list.push(r),
            RoleChange::Add(_) => {}
            RoleChange::Remove(r) => list.retain(|x| *x != r),
            RoleChange::Clear => list.clear(),
        }
        Ok(())
    })
    .await?
    .0)
}

/// Sets the Standby role. Refused while a session is active, so the role a session got is the one it loses.
pub async fn set_standby_role(inv: &Invoker<'_>, role: Option<i64>) -> Result<CreateEmbed, Error> {
    locked(inv).await?;
    Ok(update(inv, |s| {
        s.standby_role = role;
        Ok(())
    })
    .await?
    .0)
}

/// Sets which commands sub-staff may use on Standby.
pub async fn set_standby_commands(inv: &Invoker<'_>, tokens: Vec<String>) -> Result<CreateEmbed, Error> {
    let tokens = parse_standby_commands(&tokens.join(",")).map_err(UserError)?;
    Ok(update(inv, |s| {
        s.standby_commands = tokens;
        Ok(())
    })
    .await?
    .0)
}

pub async fn set_standby_max(inv: &Invoker<'_>, mins: i64) -> Result<CreateEmbed, Error> {
    if !(1..=STANDBY_MAX_CAP_MINS).contains(&mins) {
        return Err(UserError(format!("Standby max must be between 1 and {STANDBY_MAX_CAP_MINS} minutes.")).into());
    }
    Ok(update(inv, |s| {
        s.standby_max_mins = mins as i32;
        Ok(())
    })
    .await?
    .0)
}

pub async fn set_appeal_cooldown(inv: &Invoker<'_>, days: i64) -> Result<CreateEmbed, Error> {
    if !(0..=COOLDOWN_CAP_DAYS).contains(&days) {
        return Err(UserError(format!("Appeal cooldown must be between 0 and {COOLDOWN_CAP_DAYS} days.")).into());
    }
    Ok(update(inv, |s| {
        s.appeal_cooldown_days = days as i32;
        Ok(())
    })
    .await?
    .0)
}

/// Turns modmail or appeals on or off. On needs the modmail channel and ticket category.
pub async fn toggle(inv: &Invoker<'_>, key: ToggleKey, on: bool) -> Result<CreateEmbed, Error> {
    Ok(update(inv, |s| {
        toggle_check(s, on).map_err(String::from)?;
        match key {
            ToggleKey::Modmail => s.modmail_enabled = on,
            ToggleKey::Appeals => s.appeals_enabled = on,
        }
        Ok(())
    })
    .await?
    .0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_reset_only_on_change() {
        assert!(!board_reset(Some(5), Some(5)));
        assert!(board_reset(Some(5), Some(6)));
        assert!(board_reset(None, Some(6)));
        assert!(board_reset(Some(5), None));
    }

    #[test]
    fn view_lists_every_setting() {
        let mut s = store::StaffSettings::defaults(1);
        s.modmail_channel = Some(5);
        s.modmail_roles = vec![7];
        let v = serde_json::to_value(view_embed(&s)).unwrap();
        let d = v["description"].as_str().unwrap();
        for want in ["**Modmail** off", "**Modmail channel** <#5>", "**Ticket category** not set", "**Modmail roles** <@&7>", "**Standby max** 180 min", "**Appeal cooldown** 7 days", "warn, timeout, purge, voice_mute, voice_disconnect"] {
            assert!(d.contains(want), "{want} in {d}");
        }
    }
}
