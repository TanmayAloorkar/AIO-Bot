//! What happens on join, on leave, and on the scheduler tick: welcome, auto roles, goodbye, count channels.

use super::render::{ago, counter_name, goodbye_message, should_rename, welcome_message, Vars};
use super::store::{self, MemberSettings};
use crate::Data;
use poise::serenity_prelude::{self as serenity, ChannelId, EditChannel, GuildId, Member, RoleId, User};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

/// When each count channel was last renamed (in memory: a restart allows one early rename).
static RENAMED: LazyLock<Mutex<HashMap<u64, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Members Protection removed on join, so their leave gets no goodbye (raids would flood it).
static REMOVED: LazyLock<Mutex<HashMap<u64, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn note_removed(user: u64) {
    let mut m = REMOVED.lock().expect("lock");
    m.retain(|_, at| at.elapsed() < std::time::Duration::from_secs(300));
    m.insert(user, Instant::now());
}

pub fn take_removed(user: u64) -> bool {
    REMOVED.lock().expect("lock").remove(&user).is_some()
}

/// Welcome and auto roles only for members Protection let in who weren't already in quarantine.
pub fn greets(protection_acted: bool, already_quarantined: bool) -> bool {
    !protection_acted && !already_quarantined
}

/// Auto roles for a joiner; none while verification is on, so they can't skip it.
pub fn roles_to_give(s: &MemberSettings, is_bot: bool, verify_mode: &str) -> Vec<i64> {
    if is_bot {
        s.autoroles_bots.clone()
    } else if verify_mode == "off" {
        s.autoroles_humans.clone()
    } else {
        vec![]
    }
}

fn member_count(ctx: &serenity::Context, guild: GuildId) -> u64 {
    ctx.cache.guild(guild).map_or(0, |g| g.member_count)
}

fn guild_name(ctx: &serenity::Context, guild: GuildId) -> String {
    ctx.cache.guild(guild).map_or_else(String::new, |g| g.name.to_string())
}

async fn inviter_name(ctx: &serenity::Context, data: &Data, guild: GuildId, user: u64) -> Option<String> {
    let id = store::inviter_of(&data.db, guild.get() as i64, user as i64).await.ok().flatten()?;
    let cached = ctx.cache.guild(guild).and_then(|g| g.members.get(&serenity::UserId::new(id as u64)).map(|m| m.display_name().to_string()));
    Some(cached.unwrap_or_else(|| format!("user {id}")))
}

pub async fn join_vars(ctx: &serenity::Context, data: &Data, guild: GuildId, user: &User, name: &str) -> Vars {
    Vars {
        user: name.to_string(),
        mention: format!("<@{}>", user.id),
        server: guild_name(ctx, guild),
        count: member_count(ctx, guild),
        inviter: inviter_name(ctx, data, guild, user.id.get()).await,
        age: ago(*user.id.created_at(), chrono::Utc::now()),
        avatar: user.face(),
    }
}

/// Sends the welcome (channel and optional DM). Returns why it didn't send, for the test button.
pub async fn send_welcome(ctx: &serenity::Context, data: &Data, s: &MemberSettings, guild: GuildId, user: &User, name: &str) -> Result<(), String> {
    let Some(ch) = s.welcome_channel else { return Err("No welcome channel is set.".into()) };
    let v = join_vars(ctx, data, guild, user, name).await;
    ChannelId::new(ch as u64).send_message(&ctx.http, welcome_message(s, &v, user.id.get())).await.map_err(|e| format!("Couldn't post in <#{ch}>: {e}"))?;
    if s.welcome_dm {
        if let Ok(dm) = user.create_dm_channel(&ctx.http).await {
            // Members often close DMs; that's not an error worth reporting.
            let _ = dm.send_message(&ctx.http, welcome_message(s, &v, user.id.get())).await;
        }
    }
    Ok(())
}

/// After Protection let the member in (`acted` false). Verification doesn't block the welcome.
pub async fn on_join(ctx: &serenity::Context, data: &Data, member: &Member) {
    if member.guild_id != data.home_guild {
        return;
    }
    let gid = member.guild_id.get() as i64;
    let s = match store::get(&data.db, gid).await {
        Ok(s) => s,
        Err(e) => return tracing::warn!("members: loading settings failed: {e}"),
    };
    let verify = crate::safety::store::get_settings(&data.db, gid).await.map(|v| v.verify_mode).unwrap_or_else(|_| "off".into());
    for r in roles_to_give(&s, member.user.bot, &verify) {
        if let Err(e) = member.add_role(&ctx.http, RoleId::new(r as u64)).await {
            tracing::warn!("members: auto role {r} failed for {}: {e}", member.user.id);
        }
    }
    if s.welcome_enabled && !member.user.bot {
        if let Err(e) = send_welcome(ctx, data, &s, member.guild_id, &member.user, member.display_name()).await {
            tracing::warn!("members: welcome failed: {e}");
        }
    }
}

pub async fn send_goodbye(ctx: &serenity::Context, data: &Data, s: &MemberSettings, guild: GuildId, user: &User, name: &str) -> Result<(), String> {
    let Some(ch) = s.goodbye_channel else { return Err("No goodbye channel is set.".into()) };
    let v = Vars { user: name.to_string(), mention: name.to_string(), server: guild_name(ctx, guild), count: member_count(ctx, guild), inviter: inviter_name(ctx, data, guild, user.id.get()).await, age: ago(*user.id.created_at(), chrono::Utc::now()), avatar: String::new() };
    ChannelId::new(ch as u64).send_message(&ctx.http, goodbye_message(s, &v)).await.map(|_| ()).map_err(|e| format!("Couldn't post in <#{ch}>: {e}"))
}

pub async fn on_leave(ctx: &serenity::Context, data: &Data, guild: GuildId, user: &User, member: Option<&Member>) {
    if user.bot || guild != data.home_guild || take_removed(user.id.get()) {
        return;
    }
    let s = match store::get(&data.db, guild.get() as i64).await {
        Ok(s) => s,
        Err(e) => return tracing::warn!("members: loading settings failed: {e}"),
    };
    if s.goodbye_enabled {
        let name = member.map_or_else(|| user.display_name().to_string(), |m| m.display_name().to_string());
        if let Err(e) = send_goodbye(ctx, data, &s, guild, user, &name).await {
            tracing::warn!("members: goodbye failed: {e}");
        }
    }
}

/// The number a counter shows, from the cache.
pub fn count_for(ctx: &serenity::Context, guild: GuildId, kind: &str) -> Option<u64> {
    let g = ctx.cache.guild(guild)?;
    let bots = g.members.values().filter(|m| m.user.bot).count() as u64;
    Some(match kind {
        "humans" => g.member_count.saturating_sub(bots),
        "bots" => bots,
        "boosts" => g.premium_subscription_count.unwrap_or(0),
        _ => g.member_count,
    })
}

/// Renames count channels whose number changed, at most once per 10 minutes each.
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let list = match store::all_counters(&data.db).await {
        Ok(l) => l,
        Err(e) => return tracing::warn!("members: loading counters failed: {e}"),
    };
    for (g, c) in list {
        let guild = GuildId::new(g as u64);
        let Some(n) = count_for(ctx, guild, &c.kind) else { continue };
        let ch = ChannelId::new(c.channel_id as u64);
        let current = ctx.cache.guild(guild).and_then(|gd| gd.channels.get(&ch).map(|x| x.name.clone()));
        let Some(current) = current else {
            // Deleted in Discord: stop tracking it.
            let _ = store::drop_counter(&data.db, g, c.channel_id).await;
            continue;
        };
        let name = counter_name(&c.template, n);
        let last = RENAMED.lock().expect("lock").get(&ch.get()).copied();
        if should_rename(last, Instant::now(), &current, &name) {
            RENAMED.lock().expect("lock").insert(ch.get(), Instant::now());
            // Spawned: a rate-limited rename sleeps inside serenity and must not hold up the scheduler.
            let http = ctx.http.clone();
            tokio::spawn(async move {
                if let Err(e) = ch.edit(&http, EditChannel::new().name(&name)).await {
                    tracing::warn!("members: renaming count channel {ch} failed: {e}");
                }
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::MemberSettings;

    pub fn settings() -> MemberSettings {
        MemberSettings {
            guild_id: 1, welcome_enabled: false, welcome_channel: None, welcome_embed: true, welcome_title: String::new(), welcome_text: "x".into(), welcome_colour: 0,
            welcome_image: String::new(), welcome_button_label: String::new(), welcome_button_url: String::new(), welcome_dm: false, welcome_thumbnail: false, welcome_footer: String::new(), goodbye_enabled: false,
            goodbye_channel: None, goodbye_embed: false, goodbye_text: "x".into(), autoroles_humans: vec![1], autoroles_bots: vec![2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autoroles_skip_when_verification_on() {
        let s = tests_support::settings();
        assert_eq!(roles_to_give(&s, false, "off"), vec![1]);
        assert!(roles_to_give(&s, false, "quiz").is_empty());
        assert_eq!(roles_to_give(&s, true, "quiz"), vec![2]);
    }

    #[test]
    fn no_greeting_for_removed_or_still_quarantined() {
        assert!(greets(false, false));
        assert!(!greets(true, false), "Protection acted");
        assert!(!greets(false, true), "rejoined while still in quarantine");
    }

    #[test]
    fn members_removed_on_join_get_no_goodbye() {
        note_removed(42);
        assert!(take_removed(42));
        assert!(!take_removed(42), "only once");
        assert!(!take_removed(43));
    }
}
