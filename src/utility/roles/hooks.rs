//! Live behaviour: responses to messages, sticky notes, role menu presses and reaction roles.

use super::logic::{self, Cooldowns, RVars};
use super::store::{self, MenuRole, Response};
use crate::reply::{self, Tone};
use crate::Data;
use poise::serenity_prelude::{self as serenity, ChannelId, ComponentInteraction, ComponentInteractionDataKind, CreateInteractionResponseFollowup, GuildId, MessageId, ReactionType, RoleId};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// What a message needs to be checked against, kept in memory so busy channels cost no database reads.
#[derive(Default)]
pub struct Cached {
    pub prefix: String,
    pub responses: Vec<Response>,
    pub sticky_channels: HashSet<i64>,
    /// Message id → menu id, for reaction menus.
    pub reaction_menus: HashMap<i64, i64>,
}

static CACHE: LazyLock<RwLock<Option<Arc<Cached>>>> = LazyLock::new(|| RwLock::new(None));
static COOLDOWNS: LazyLock<Cooldowns> = LazyLock::new(Cooldowns::default);
static STICKY_GEN: LazyLock<Mutex<HashMap<u64, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Bumped by every invalidation, so a load that began before a save can't store its stale snapshot.
static CACHE_GEN: AtomicU64 = AtomicU64::new(0);

/// Drop the cache; the next message reloads it. Call after any save.
pub async fn invalidate() {
    CACHE_GEN.fetch_add(1, Ordering::SeqCst);
    *CACHE.write().await = None;
}

/// Stores `value` unless the cache was invalidated since the load began (`start` is the generation then).
pub fn store_if_current<T>(slot: &mut Option<T>, start: u64, now: u64, value: T) -> bool {
    if start != now {
        return false;
    }
    *slot = Some(value);
    true
}

pub(crate) async fn cached(data: &Data) -> Option<Arc<Cached>> {
    if let Some(c) = CACHE.read().await.as_ref() {
        return Some(c.clone());
    }
    let gid = data.home_guild.get() as i64;
    let start = CACHE_GEN.load(Ordering::SeqCst);
    let load = async {
        let menus = store::menus(&data.db, gid).await?;
        Ok::<_, sqlx::Error>(Cached {
            prefix: store::prefix(&data.db, gid).await?,
            responses: store::responses(&data.db, gid).await?,
            sticky_channels: store::stickies(&data.db, gid).await?.into_iter().map(|s| s.channel_id).collect(),
            reaction_menus: menus.into_iter().filter(|m| m.kind == "reactions").filter_map(|m| m.message_id.map(|id| (id, m.id))).collect(),
        })
    };
    match load.await {
        Ok(c) => {
            let c = Arc::new(c);
            let mut slot = CACHE.write().await;
            let mut next = None;
            store_if_current(&mut next, start, CACHE_GEN.load(Ordering::SeqCst), c.clone());
            if next.is_some() {
                *slot = next;
            }
            Some(c)
        }
        Err(e) => {
            tracing::warn!("roles: loading cache failed: {e}");
            None
        }
    }
}

/// The first response a message triggers: commands before auto responses. Returns it with the command arguments.
pub fn first_match<'a>(c: &'a Cached, content: &str, channel: i64, roles: &[i64]) -> Option<(&'a Response, String)> {
    ["command", "keyword"].into_iter().find_map(|kind| c.responses.iter().filter(|r| r.kind == kind).find_map(|r| logic::matches(r, content, &c.prefix).filter(|_| logic::allowed(r, channel, roles)).map(|a| (r, a))))
}

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &serenity::Message) {
    if msg.guild_id != Some(data.home_guild) {
        return;
    }
    let Some(c) = cached(data).await else { return };
    // Bots are ignored, so two sticky bots in one channel can't keep reposting over each other.
    if !msg.author.bot && c.sticky_channels.contains(&(msg.channel_id.get() as i64)) {
        schedule_sticky(ctx, data, msg.channel_id);
    }
    if msg.author.bot || msg.content.is_empty() {
        return;
    }
    let roles: Vec<i64> = msg.member.as_ref().map(|m| m.roles.iter().map(|r| r.get() as i64).collect()).unwrap_or_default();
    let Some((r, args)) = first_match(&c, &msg.content, msg.channel_id.get() as i64, &roles) else { return };
    if !COOLDOWNS.ready(r.id, msg.channel_id.get(), r.cooldown_secs, Instant::now()) {
        return;
    }
    let vars = RVars {
        user: msg.member.as_ref().and_then(|m| m.nick.clone()).unwrap_or_else(|| msg.author.display_name().to_string()),
        mention: format!("<@{}>", msg.author.id),
        server: ctx.cache.guild(data.home_guild).map_or_else(String::new, |g| g.name.to_string()),
        channel: format!("<#{}>", msg.channel_id),
        args,
    };
    let reply_to = r.reply.then_some((msg.channel_id.get(), msg.id.get()));
    if let Err(e) = msg.channel_id.send_message(&ctx.http, logic::reply_message(r, &vars, msg.author.id.get(), reply_to)).await {
        tracing::warn!("roles: response {} failed: {e}", r.id);
        return;
    }
    if let Err(e) = store::bump_uses(&data.db, r.id).await {
        tracing::warn!("roles: counting use failed: {e}");
    }
    if r.delete_trigger && r.kind == "command" {
        let _ = msg.delete(&ctx.http).await;
    }
}

/// Starts a new quiet window for `channel`; only the latest window's repost runs.
pub fn bump_generation(channel: u64) -> u64 {
    let mut m = STICKY_GEN.lock().expect("lock");
    let g = m.entry(channel).or_insert(0);
    *g += 1;
    *g
}

pub fn is_current(channel: u64, generation: u64) -> bool {
    STICKY_GEN.lock().expect("lock").get(&channel) == Some(&generation)
}

fn schedule_sticky(ctx: &serenity::Context, data: &Data, channel: ChannelId) {
    let g = bump_generation(channel.get());
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        if is_current(channel.get(), g) {
            repost_sticky(&ctx, &data, channel).await;
        }
    });
}

/// Deletes the channel's old sticky and posts it again at the bottom.
pub async fn repost_sticky(ctx: &serenity::Context, data: &Data, channel: ChannelId) {
    let s = match store::get_sticky(&data.db, channel.get() as i64).await {
        Ok(Some(s)) => s,
        Ok(None) => return,
        Err(e) => return tracing::warn!("roles: loading sticky failed: {e}"),
    };
    if let Some(old) = s.message_id {
        let _ = channel.delete_message(&ctx.http, MessageId::new(old as u64)).await;
    }
    match channel.send_message(&ctx.http, logic::sticky_message(&s)).await {
        Ok(m) => {
            if let Err(e) = store::set_sticky_message(&data.db, s.guild_id, s.channel_id, Some(m.id.get() as i64)).await {
                tracing::warn!("roles: saving sticky message id failed: {e}");
            }
        }
        Err(e) => tracing::warn!("roles: posting sticky in {channel} failed: {e}"),
    }
}

/// A role the bot may hand out right now: exists, isn't @everyone or managed, and is below the bot.
pub async fn role_ok(ctx: &serenity::Context, guild: GuildId, role: i64) -> bool {
    let Ok(top) = crate::safety::quarantine::bot_top(ctx, guild).await else { return false };
    ctx.cache.guild(guild).is_some_and(|g| g.roles.get(&RoleId::new(role as u64)).is_some_and(|r| !r.managed && r.id.get() != guild.get() && r.position < top))
}

async fn quarantined(data: &Data, guild: GuildId, user: serenity::UserId) -> bool {
    crate::safety::store::quarantine_get(&data.db, guild.get() as i64, user.get() as i64).await.map(|q| q.is_some()).unwrap_or(true)
}

/// Custom emoji match by id (their names can change); Unicode ones by text.
fn same_emoji(a: &ReactionType, b: &ReactionType) -> bool {
    match (a, b) {
        (ReactionType::Custom { id: x, .. }, ReactionType::Custom { id: y, .. }) => x == y,
        (ReactionType::Unicode(x), ReactionType::Unicode(y)) => x == y,
        _ => false,
    }
}

/// The menu role whose emoji is `emoji`.
pub fn role_for_emoji(rs: &[MenuRole], emoji: &ReactionType) -> Option<i64> {
    rs.iter().find(|r| logic::parse_emoji(&r.emoji).is_some_and(|e| same_emoji(&e, emoji))).map(|r| r.role_id)
}

/// Mode `one` swaps roles: the old role may only go when the new one was really given.
pub fn removes_allowed(mode: &str, wanted_adds: usize, added: usize) -> bool {
    !(mode == "one" && wanted_adds > 0 && added == 0)
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    if let serenity::Interaction::Component(ci) = interaction {
        if ci.data.custom_id.starts_with("rr:") && ci.guild_id == Some(data.home_guild) {
            if let Err(e) = on_component(ctx, data, ci).await {
                tracing::error!("role menu interaction failed: {e:?}");
            }
        }
    }
}

fn done(title: &str, lines: &[(&str, String)]) -> serenity::CreateEmbed {
    reply::done(Tone::Members, title, lines, None)
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<(), crate::Error> {
    ci.defer_ephemeral(&ctx.http).await?;
    let embed = match press(ctx, data, ci).await {
        Ok(e) => e,
        Err(m) => reply::refused(&m, false),
    };
    ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(embed).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
}

async fn press(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<serenity::CreateEmbed, String> {
    let guild = ci.guild_id.ok_or("This only works in the server.")?;
    let parts: Vec<&str> = ci.data.custom_id.split(':').collect();
    let (menu_id, picks): (i64, Vec<i64>) = match (parts.as_slice(), &ci.data.kind) {
        (["rr", "b", m, r], _) => (m.parse().map_err(|_| STALE)?, vec![r.parse().map_err(|_| STALE)?]),
        (["rr", "s", m], ComponentInteractionDataKind::StringSelect { values }) => (m.parse().map_err(|_| STALE)?, values.iter().filter_map(|v| v.parse().ok()).collect()),
        _ => return Err(STALE.into()),
    };
    let menu = store::menu_any(&data.db, menu_id).await.map_err(|_| GENERIC)?.filter(|m| m.guild_id == guild.get() as i64).ok_or(STALE)?;
    let rs = store::menu_roles(&data.db, menu.id).await.map_err(|_| GENERIC)?;
    let member = ci.member.as_ref().ok_or(GENERIC)?;
    if quarantined(data, guild, member.user.id).await {
        return Err("You can't use role menus while you're in quarantine.".into());
    }
    let have: Vec<i64> = member.roles.iter().map(|r| r.get() as i64).collect();
    let ids: Vec<i64> = rs.iter().map(|r| r.role_id).collect();
    let (add, remove) = logic::toggle(&have, &ids, &picks, &menu.mode);
    let mut added = vec![];
    let mut removed = vec![];
    let mut skipped = vec![];
    for r in &add {
        if !role_ok(ctx, guild, *r).await {
            skipped.push(*r);
        } else if member.add_role(&ctx.http, RoleId::new(*r as u64)).await.is_ok() {
            added.push(*r);
        } else {
            skipped.push(*r);
        }
    }
    if removes_allowed(&menu.mode, add.len(), added.len()) {
        for r in &remove {
            if member.remove_role(&ctx.http, RoleId::new(*r as u64)).await.is_ok() {
                removed.push(*r);
            }
        }
    }
    let list = |v: &[i64]| if v.is_empty() { None } else { Some(v.iter().map(|r| format!("<@&{r}>")).collect::<Vec<_>>().join(" ")) };
    let mut lines = vec![];
    for (k, v) in [("Added", list(&added)), ("Removed", list(&removed)), ("Couldn't change", list(&skipped))] {
        if let Some(v) = v {
            lines.push((k, v));
        }
    }
    if lines.is_empty() {
        return Err("Nothing to change.".into());
    }
    Ok(done("Roles updated", &lines))
}

const STALE: &str = "This menu is out of date. Ask staff to post it again.";
const GENERIC: &str = "Something went wrong. Try again in a moment.";

pub async fn on_reaction(ctx: &serenity::Context, data: &Data, r: &serenity::Reaction, added: bool) {
    let (Some(guild), Some(user)) = (r.guild_id, r.user_id) else { return };
    if guild != data.home_guild || user == ctx.cache.current_user().id {
        return;
    }
    let Some(c) = cached(data).await else { return };
    let Some(menu_id) = c.reaction_menus.get(&(r.message_id.get() as i64)).copied() else { return };
    let (Ok(Some(menu)), Ok(rs)) = (store::menu_any(&data.db, menu_id).await, store::menu_roles(&data.db, menu_id).await) else { return };
    let Some(role) = role_for_emoji(&rs, &r.emoji) else { return };
    if quarantined(data, guild, user).await {
        return;
    }
    let Ok(member) = guild.member(ctx, user).await else { return };
    if member.user.bot {
        return;
    }
    let have: Vec<i64> = member.roles.iter().map(|x| x.get() as i64).collect();
    let ids: Vec<i64> = rs.iter().map(|x| x.role_id).collect();
    let (add, remove): (Vec<i64>, Vec<i64>) = if added {
        let (a, rm) = logic::toggle(&have, &ids, &[role], &menu.mode);
        // A reaction only ever adds; an already-held role stays.
        (a, if menu.mode == "one" { rm.into_iter().filter(|x| *x != role).collect() } else { vec![] })
    } else {
        (vec![], have.contains(&role).then_some(role).into_iter().collect())
    };
    let wanted = add.len();
    let mut gave = 0;
    for x in add {
        if role_ok(ctx, guild, x).await {
            match member.add_role(&ctx.http, RoleId::new(x as u64)).await {
                Ok(()) => gave += 1,
                Err(e) => tracing::warn!("roles: reaction role {x} failed: {e}"),
            }
        }
    }
    if removes_allowed(&menu.mode, wanted, gave) {
        for x in remove {
            let _ = member.remove_role(&ctx.http, RoleId::new(x as u64)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(id: i64, kind: &str, trigger: &str) -> Response {
        Response {
            id, guild_id: 1, kind: kind.into(), trigger: trigger.into(), matching: "contains".into(), text: "hi".into(), embed: false, title: String::new(), colour: 0, reply: true,
            delete_trigger: false, cooldown_secs: 5, channels: vec![], roles: vec![], enabled: true, uses: 0,
        }
    }

    #[test]
    fn sticky_debounce_generation() {
        let a = bump_generation(9_001);
        let b = bump_generation(9_001);
        assert!(!is_current(9_001, a) && is_current(9_001, b));
        let other = bump_generation(9_002);
        assert!(is_current(9_002, other) && is_current(9_001, b), "channels are independent");
    }

    #[test]
    fn commands_beat_keywords_and_channel_limits_apply() {
        let mut k = resp(1, "keyword", "rules");
        let c = resp(2, "command", "rules");
        let cache = Cached { prefix: "!".into(), responses: vec![k.clone(), c.clone()], ..Default::default() };
        assert_eq!(first_match(&cache, "!rules", 5, &[]).map(|(r, _)| r.id), Some(2));
        assert_eq!(first_match(&cache, "the rules?", 5, &[]).map(|(r, _)| r.id), Some(1));
        k.channels = vec![7];
        let cache = Cached { prefix: "!".into(), responses: vec![k], ..Default::default() };
        assert!(first_match(&cache, "the rules?", 5, &[]).is_none());
        assert!(first_match(&cache, "the rules?", 7, &[]).is_some());
    }

    #[test]
    fn custom_emoji_matches_by_id() {
        let rs = vec![MenuRole { role_id: 1, emoji: "<:old:123456789012345678>".into() }];
        let renamed = ReactionType::Custom { animated: false, id: serenity::EmojiId::new(123456789012345678), name: Some("renamed".into()) };
        let other = ReactionType::Custom { animated: false, id: serenity::EmojiId::new(5), name: Some("old".into()) };
        assert_eq!(role_for_emoji(&rs, &renamed), Some(1));
        assert_eq!(role_for_emoji(&rs, &other), None);
    }

    #[test]
    fn mode_one_keeps_the_old_role_when_nothing_was_added() {
        assert!(!removes_allowed("one", 1, 0));
        assert!(removes_allowed("one", 1, 1) && removes_allowed("one", 0, 0), "plain un-pick still removes");
        assert!(removes_allowed("any", 1, 0));
    }

    #[test]
    fn stale_cache_load_is_not_stored() {
        let mut slot: Option<u8> = None;
        assert!(!store_if_current(&mut slot, 3, 4, 9) && slot.is_none(), "invalidated during the load");
        assert!(store_if_current(&mut slot, 4, 4, 9) && slot == Some(9));
    }

    #[test]
    fn emoji_maps_to_role() {
        let rs = vec![MenuRole { role_id: 1, emoji: "🎨".into() }, MenuRole { role_id: 2, emoji: "🎮".into() }];
        assert_eq!(role_for_emoji(&rs, &ReactionType::Unicode("🎮".into())), Some(2));
        assert_eq!(role_for_emoji(&rs, &ReactionType::Unicode("🔥".into())), None);
    }
}
