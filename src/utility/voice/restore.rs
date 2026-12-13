//! Backups against the live server: take a snapshot, preview a restore, and create what is missing (never delete or change anything).

use super::logic::{self, Act, Bk, Existing, Kind, Outcome, Selection, Snapshot, SCategory, SChannel, SOverwrite, SRole};
use super::store;
use crate::invoker::Invoker;
use crate::moderation::perms::require_administrator;
use crate::{reply, Data, Error, UserError};
use chrono::Utc;
use poise::serenity_prelude::{
    self as serenity, ChannelType, ComponentInteraction, CreateActionRow, CreateChannel, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage, EditInteractionResponse, EditRole, Guild,
    Permissions, PermissionOverwriteType,
};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

static RUNNING: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Frees a server's restore slot when dropped.
struct Slot(u64);

impl Slot {
    fn take(guild: u64) -> Option<Slot> {
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).insert(guild).then_some(Slot(guild))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

fn kind_of(t: ChannelType) -> Option<Kind> {
    Some(match t {
        ChannelType::Text => Kind::Text,
        ChannelType::Voice => Kind::Voice,
        ChannelType::News => Kind::News,
        ChannelType::Stage => Kind::Stage,
        ChannelType::Forum => Kind::Forum,
        _ => return None,
    })
}

fn channel_type(k: Kind) -> ChannelType {
    match k {
        Kind::Text => ChannelType::Text,
        Kind::Voice => ChannelType::Voice,
        Kind::News => ChannelType::News,
        Kind::Stage => ChannelType::Stage,
        Kind::Forum => ChannelType::Forum,
    }
}

fn saved_overwrites(g: &Guild, list: &[serenity::PermissionOverwrite]) -> Vec<SOverwrite> {
    list.iter()
        .filter_map(|o| {
            let PermissionOverwriteType::Role(r) = o.kind else { return None };
            let role = if r.get() == g.id.get() { "@everyone".to_string() } else { g.roles.get(&r).filter(|x| !x.managed)?.name.clone() };
            Some(SOverwrite { role, allow: o.allow.bits(), deny: o.deny.bits() })
        })
        .collect()
}

/// The server's roles, categories and channels as a snapshot (no @everyone, no bot-managed roles).
pub fn snapshot(g: &Guild) -> Snapshot {
    let mut roles: Vec<&serenity::Role> = g.roles.values().filter(|r| r.id.get() != g.id.get() && !r.managed).collect();
    roles.sort_by_key(|r| r.position);
    let mut cats: Vec<&serenity::GuildChannel> = g.channels.values().filter(|c| c.kind == ChannelType::Category).collect();
    cats.sort_by_key(|c| c.position);
    let mut chans: Vec<&serenity::GuildChannel> = g.channels.values().filter(|c| kind_of(c.kind).is_some()).collect();
    chans.sort_by_key(|c| c.position);
    Snapshot {
        roles: roles.iter().map(|r| SRole { name: r.name.clone(), colour: r.colour.0, hoist: r.hoist, mentionable: r.mentionable, permissions: r.permissions.bits() }).collect(),
        categories: cats.iter().map(|c| SCategory { name: c.name.clone(), overwrites: saved_overwrites(g, &c.permission_overwrites) }).collect(),
        channels: chans
            .iter()
            .filter_map(|c| {
                Some(SChannel {
                    name: c.name.clone(),
                    kind: kind_of(c.kind)?,
                    topic: c.topic.clone().unwrap_or_default(),
                    nsfw: c.nsfw,
                    slowmode: c.rate_limit_per_user.unwrap_or(0),
                    bitrate: c.bitrate.unwrap_or(0),
                    user_limit: c.user_limit.unwrap_or(0),
                    category: c.parent_id.and_then(|p| g.channels.get(&p)).map(|p| p.name.clone()),
                    overwrites: saved_overwrites(g, &c.permission_overwrites),
                })
            })
            .collect(),
    }
}

fn existing(g: &Guild) -> Existing {
    Existing::new(
        g.roles.values().map(|r| r.name.clone()).collect(),
        g.channels.values().filter(|c| c.kind == ChannelType::Category).map(|c| c.name.clone()).collect(),
        g.channels.values().filter_map(|c| Some((c.name.clone(), kind_of(c.kind)?))).collect(),
    )
}

fn not_loaded<T>() -> Result<T, Error> {
    Err(UserError("The server's data isn't loaded yet. Try again in a moment.".into()).into())
}

/// The restore preview for `/backup restore`.
pub async fn start(inv: &Invoker<'_>, name: &str) -> Result<(CreateEmbed, Vec<CreateActionRow>), Error> {
    require_administrator(inv).await?;
    let Some(b) = store::get_backup(&inv.data.db, inv.guild_id.get() as i64, name).await? else { return Err(UserError("There is no backup with that name.".into()).into()) };
    let snap = logic::decode(&b.data)?;
    let Some(now) = inv.ctx.cache.guild(inv.guild_id).map(|g| existing(&g)) else { return not_loaded() };
    let plan = logic::plan(&snap, &now);
    let exp = Utc::now().timestamp() + logic::RESTORE_TTL_SECS;
    Ok((logic::preview_embed(&b.name, &plan, Selection::default()), logic::restore_components(b.id, Selection::default(), exp, &plan)))
}

fn update(embed: CreateEmbed, rows: Vec<CreateActionRow>) -> CreateInteractionResponse {
    CreateInteractionResponse::UpdateMessage(CreateInteractionResponseMessage::new().embed(embed).components(rows))
}

pub async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, bk: Bk) -> Result<(), Error> {
    let Some(guild) = ci.guild_id else { return Ok(()) };
    let inv = Invoker::from_interaction(ctx, data, guild, &ci.user);
    let stop = |text: &str| update(reply::refused(text, false), vec![]);
    if bk.expired(Utc::now().timestamp()) {
        ci.create_response(&ctx.http, stop("This restore expired. Run /backup restore again.")).await?;
        return Ok(());
    }
    if require_administrator(&inv).await.is_err() {
        ci.create_response(&ctx.http, stop("You need Administrator for this.")).await?;
        return Ok(());
    }
    if bk.act == Act::Cancel {
        ci.create_response(&ctx.http, update(reply::done(reply::Tone::Config, "Restore cancelled", &[], Some("Nothing was changed.")), vec![])).await?;
        return Ok(());
    }
    let Some(b) = store::get_backup_by_id(&data.db, guild.get() as i64, bk.id).await? else {
        ci.create_response(&ctx.http, stop("That backup was deleted.")).await?;
        return Ok(());
    };
    let snap = logic::decode(&b.data)?;
    let Some(now) = ctx.cache.guild(guild).map(|g| existing(&g)) else {
        ci.create_response(&ctx.http, stop("The server's data isn't loaded yet. Run /backup restore again.")).await?;
        return Ok(());
    };
    let plan = logic::plan(&snap, &now);
    let sel = Selection::from_mask(bk.mask);
    match bk.act {
        Act::Toggle(p) => {
            let sel = sel.toggle(p);
            ci.create_response(&ctx.http, update(logic::preview_embed(&b.name, &plan, sel), logic::restore_components(b.id, sel, bk.exp, &plan))).await?;
        }
        Act::Apply => {
            let Some(_slot) = Slot::take(guild.get()) else {
                ci.create_response(&ctx.http, stop("A restore is already running. Wait for it to finish.")).await?;
                return Ok(());
            };
            let chosen = logic::chosen(&plan, sel, logic::RESTORE_CAP);
            let working = reply::done(reply::Tone::Config, &format!("💾 Restoring {}", b.name), &[("Creating", logic::counts_text(chosen.roles.len(), chosen.categories.len(), chosen.channels.len()))], Some("This takes a moment."));
            ci.create_response(&ctx.http, update(working, vec![])).await?;
            let outcomes = create_all(ctx, guild, &chosen).await;
            let made = outcomes.iter().filter(|o| o.error.is_none()).count();
            let _ = store::log_restore(&data.db, guild.get() as i64, &b.name, &format!("{made} of {} items created", outcomes.len()), &inv.by()).await;
            ci.edit_response(&ctx.http, EditInteractionResponse::new().embed(logic::result_embed(&b.name, &outcomes, chosen.left)).components(vec![])).await?;
        }
        Act::Cancel => {}
    }
    Ok(())
}

fn fail(kind: &'static str, name: &str, e: impl std::fmt::Display) -> Outcome {
    Outcome { kind, name: name.to_string(), error: Some(e.to_string()) }
}

fn ok(kind: &'static str, name: &str) -> Outcome {
    Outcome { kind, name: name.to_string(), error: None }
}

/// Creates the chosen items, roles then categories then channels, one at a time; every failure is reported and the rest carry on.
async fn create_all(ctx: &serenity::Context, guild: serenity::GuildId, c: &logic::Chosen) -> Vec<Outcome> {
    let pause = || tokio::time::sleep(Duration::from_millis(350));
    let mut out = vec![];
    // Names to ids, from the live server first, then what this run creates.
    let (mut roles, mut cats): (HashMap<String, u64>, HashMap<String, serenity::ChannelId>) = ctx
        .cache
        .guild(guild)
        .map(|g| {
            let mut r: HashMap<String, u64> = g.roles.values().map(|r| (r.name.to_lowercase(), r.id.get())).collect();
            r.insert("@everyone".into(), guild.get());
            (r, g.channels.values().filter(|c| c.kind == ChannelType::Category).map(|c| (c.name.to_lowercase(), c.id)).collect())
        })
        .unwrap_or_default();
    for r in &c.roles {
        let build = EditRole::new().name(&r.name).colour(r.colour).hoist(r.hoist).mentionable(r.mentionable).permissions(Permissions::from_bits_truncate(r.permissions));
        match guild.create_role(&ctx.http, build).await {
            Ok(made) => {
                roles.insert(r.name.to_lowercase(), made.id.get());
                out.push(ok("role", &r.name));
            }
            Err(e) => out.push(fail("role", &r.name, e)),
        }
        pause().await;
    }
    for cat in &c.categories {
        let build = CreateChannel::new(&cat.name).kind(ChannelType::Category).permissions(logic::map_overwrites(&cat.overwrites, &roles));
        match guild.create_channel(&ctx.http, build).await {
            Ok(made) => {
                cats.insert(cat.name.to_lowercase(), made.id);
                out.push(ok("category", &cat.name));
            }
            Err(e) => out.push(fail("category", &cat.name, e)),
        }
        pause().await;
    }
    for ch in &c.channels {
        let mut build = CreateChannel::new(&ch.name).kind(channel_type(ch.kind)).nsfw(ch.nsfw).permissions(logic::map_overwrites(&ch.overwrites, &roles));
        match ch.kind {
            Kind::Text | Kind::News | Kind::Forum => {
                if !ch.topic.is_empty() {
                    build = build.topic(&ch.topic);
                }
                if ch.slowmode > 0 {
                    build = build.rate_limit_per_user(ch.slowmode);
                }
            }
            Kind::Voice | Kind::Stage => {
                if ch.bitrate > 0 {
                    build = build.bitrate(ch.bitrate);
                }
                if ch.user_limit > 0 {
                    build = build.user_limit(ch.user_limit);
                }
            }
        }
        if let Some(p) = ch.category.as_ref().and_then(|n| cats.get(&n.to_lowercase())) {
            build = build.category(*p);
        }
        match guild.create_channel(&ctx.http, build).await {
            Ok(_) => out.push(ok("channel", &ch.name)),
            Err(e) => out.push(fail("channel", &ch.name, e)),
        }
        pause().await;
    }
    out
}
