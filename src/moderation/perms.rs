use crate::moderation::access::{self, roles_for, CommandKey};
use crate::settings::{self, GuildSettings};
use crate::invoker::Invoker;
use crate::staff::logic::{is_staff, is_substaff_only, standby_allows, StandbyCmd};
use crate::staff::store::{active_standby, get_settings, StaffSettings};
use crate::{Error, UserError};
use poise::serenity_prelude::{self as serenity, GuildId, Member, Permissions, UserId};

#[derive(Debug, Clone, PartialEq)]
pub struct MemberFacts {
    pub user_id: u64,
    pub is_owner: bool,
    pub permissions: serenity::Permissions,
    pub role_ids: Vec<u64>,
    pub top_role_position: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    NotModerator,
    TargetIsSelf,
    TargetIsOwner,
    TargetProtected,
    TargetNotBelowYou,
    TargetNotBelowBot,
}

impl Denied {
    pub fn message(&self) -> &'static str {
        match self {
            Denied::NotModerator => "You don't have permission to use this command.",
            Denied::TargetIsSelf => "You can't do that to yourself.",
            Denied::TargetIsOwner => "You can't do that to the server owner.",
            Denied::TargetProtected => "That user has a protected role.",
            Denied::TargetNotBelowYou => "That user's highest role is not below yours.",
            Denied::TargetNotBelowBot => "That user's highest role is not below mine.",
        }
    }
}

fn has_role(m: &MemberFacts, roles: &[i64]) -> bool {
    m.role_ids.iter().any(|r| roles.contains(&(*r as i64)))
}

fn is_admin(m: &MemberFacts) -> bool {
    m.is_owner || m.permissions.contains(Permissions::ADMINISTRATOR)
}

pub fn can_moderate(invoker: &MemberFacts, s: &GuildSettings, required: Permissions) -> bool {
    can_moderate_with(invoker, required, &s.mod_roles)
}

/// Admin, the Discord permission, or one of `allowed` (the mod roles a command override leaves).
pub fn can_moderate_with(invoker: &MemberFacts, required: Permissions, allowed: &[i64]) -> bool {
    is_admin(invoker) || invoker.permissions.contains(required) || has_role(invoker, allowed)
}

pub fn can_target(
    invoker: &MemberFacts,
    target: Option<&MemberFacts>,
    bot: &MemberFacts,
    s: &GuildSettings,
) -> Result<(), Denied> {
    let Some(t) = target else { return Ok(()) };
    if t.user_id == invoker.user_id {
        return Err(Denied::TargetIsSelf);
    }
    if t.is_owner {
        return Err(Denied::TargetIsOwner);
    }
    if !is_admin(invoker) && has_role(t, &s.protected_roles) {
        return Err(Denied::TargetProtected);
    }
    if !invoker.is_owner && t.top_role_position >= invoker.top_role_position {
        return Err(Denied::TargetNotBelowYou);
    }
    if t.top_role_position >= bot.top_role_position {
        return Err(Denied::TargetNotBelowBot);
    }
    Ok(())
}

pub fn is_exempt_from_auto(m: &MemberFacts, s: &GuildSettings) -> bool {
    is_admin(m) || has_role(m, &s.protected_roles)
}

pub async fn member_facts(
    ctx: &serenity::Context,
    guild_id: GuildId,
    member: &Member,
) -> Result<MemberFacts, Error> {
    let g = ctx.cache.guild(guild_id).ok_or("guild not in cache")?;
    let top = member
        .roles
        .iter()
        .filter_map(|r| g.roles.get(r))
        .map(|r| r.position)
        .max()
        .unwrap_or(0);
    Ok(MemberFacts {
        user_id: member.user.id.get(),
        is_owner: g.owner_id == member.user.id,
        permissions: g.member_permissions(member),
        role_ids: member.roles.iter().map(|r| r.get()).collect(),
        top_role_position: top,
    })
}

pub async fn require_member(inv: &Invoker<'_>, user: UserId) -> Result<Member, Error> {
    match inv.guild_id.member(inv.ctx, user).await {
        Ok(m) => Ok(m),
        Err(e) if is_absent(&e) => Err(UserError("That user is not in this server.".into()).into()),
        Err(e) => Err(e.into()),
    }
}

/// Discord says the user is not a member: Unknown Member (10007) or Unknown User (10013).
/// Any other failure (rate limit, 5xx) must not be read as "absent".
pub(crate) fn is_absent(e: &serenity::Error) -> bool {
    matches!(e, serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(r)) if is_unknown_member_code(r.error.code))
}

fn is_unknown_member_code(code: isize) -> bool {
    matches!(code, 10007 | 10013)
}

/// Discord says the ban does not exist: HTTP 404 or Unknown Ban (10026).
pub(crate) fn is_unknown_ban(e: &serenity::Error) -> bool {
    matches!(e, serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(r)) if r.status_code.as_u16() == 404 || is_unknown_ban_code(r.error.code))
}

fn is_unknown_ban_code(code: isize) -> bool {
    code == 10026
}

/// Sub-staff never act on raw Discord permissions: only on Standby, only the admin-chosen commands.
/// `standby` is the command (and, for a timeout, its seconds) when the caller has a Standby mapping.
pub fn gate(
    invoker: &MemberFacts,
    gs: &GuildSettings,
    ss: &StaffSettings,
    required: Permissions,
    allowed: &[i64],
    standby: Option<(StandbyCmd, Option<i64>)>,
    session_active: bool,
) -> Result<(), String> {
    if !is_substaff_only(invoker, gs, ss) {
        return if can_moderate_with(invoker, required, allowed) { Ok(()) } else { Err(Denied::NotModerator.message().into()) };
    }
    let Some((cmd, secs)) = standby else { return Err(Denied::NotModerator.message().into()) };
    if !session_active {
        return Err("Standby isn't active. Start it with /standby on.".into());
    }
    if !ss.standby_commands.iter().any(|c| c == cmd.token()) {
        return Err("That command isn't allowed on Standby.".into());
    }
    // A timeout without its duration cannot be cap-checked, so it is refused.
    if (cmd == StandbyCmd::Timeout && secs.is_none()) || !standby_allows(cmd, &ss.standby_commands, true, secs) {
        return Err("On Standby, timeouts can be at most 1 hour.".into());
    }
    Ok(())
}

/// View-only access: like `gate` with no Standby mapping, but sub-staff may look.
pub fn gate_view(invoker: &MemberFacts, gs: &GuildSettings, ss: &StaffSettings, required: Permissions) -> Result<(), String> {
    if is_staff(invoker, gs, ss) {
        return Ok(());
    }
    gate(invoker, gs, ss, required, &gs.mod_roles, None, false)
}

pub async fn authorize(
    inv: &Invoker<'_>,
    required: Permissions,
    target: Option<UserId>,
) -> Result<GuildSettings, Error> {
    authorize_inner(inv, required, target, None, None, false).await
}

/// Like `authorize`, for a command whose mod-role access an override can narrow.
pub async fn authorize_key(inv: &Invoker<'_>, required: Permissions, target: Option<UserId>, key: CommandKey) -> Result<GuildSettings, Error> {
    authorize_inner(inv, required, target, Some(key), None, false).await
}

/// For view-only commands: also lets sub-staff through. Never use for anything that changes state.
pub async fn authorize_view(inv: &Invoker<'_>, required: Permissions, target: Option<UserId>) -> Result<GuildSettings, Error> {
    authorize_inner(inv, required, target, None, None, true).await
}

/// Like `authorize`, but a sub-staff-only invoker passes when Standby allows `cmd`.
/// For `Timeout`, `timeout_secs` must be `Some(effective seconds)`.
pub async fn authorize_cmd(
    inv: &Invoker<'_>,
    required: Permissions,
    target: Option<UserId>,
    cmd: StandbyCmd,
    timeout_secs: Option<i64>,
) -> Result<GuildSettings, Error> {
    authorize_inner(inv, required, target, Some(cmd.into()), Some((cmd, timeout_secs)), false).await
}

async fn authorize_inner(
    inv: &Invoker<'_>,
    required: Permissions,
    target: Option<UserId>,
    key: Option<CommandKey>,
    standby: Option<(StandbyCmd, Option<i64>)>,
    view: bool,
) -> Result<GuildSettings, Error> {
    let guild_id = inv.guild_id;
    let s = settings::get_or_create(&inv.data.db, guild_id.get() as i64).await?;
    let sctx = inv.ctx;
    let invoker_m = require_member(inv, inv.user.id).await?;
    let invoker = member_facts(sctx, guild_id, &invoker_m).await?;
    let ss = get_settings(&inv.data.db, guild_id.get() as i64).await?;
    let active = standby.is_some()
        && is_substaff_only(&invoker, &s, &ss)
        && active_standby(&inv.data.db, guild_id.get() as i64, inv.user.id.get() as i64).await?.is_some();
    let allowed = match key {
        Some(k) => roles_for(&access::load(&inv.data.db, guild_id.get() as i64).await?, k, &s.mod_roles),
        None => s.mod_roles.clone(),
    };
    let gated = if view { gate_view(&invoker, &s, &ss, required) } else { gate(&invoker, &s, &ss, required, &allowed, standby, active) };
    gated.map_err(UserError)?;
    let bot_id = sctx.cache.current_user().id;
    let bot_m = require_member(inv, bot_id).await?;
    let bot = member_facts(sctx, guild_id, &bot_m).await?;
    // Target not in server: nothing to rank-check (e.g. banning an absent user).
    let target_facts = match target {
        Some(id) => match guild_id.member(sctx, id).await {
            Ok(m) => Some(member_facts(sctx, guild_id, &m).await?),
            Err(e) if is_absent(&e) => None,
            Err(e) => return Err(e.into()),
        },
        None => None,
    };
    can_target(&invoker, target_facts.as_ref(), &bot, &s).map_err(|d| UserError(d.message().into()))?;
    Ok(s)
}

/// Owner, Administrator or Manage Server.
pub async fn require_manage_server(inv: &Invoker<'_>) -> Result<(), Error> {
    let denied = || UserError("You need Manage Server to use /config.".into());
    // Only "absent" (a UserError from require_member) is a denial; HTTP/rate-limit errors propagate.
    let m = require_member(inv, inv.user.id).await.map_err(|e| if e.is::<UserError>() { denied().into() } else { e })?;
    let ok = inv.ctx.cache.guild(inv.guild_id).is_some_and(|g| {
        g.owner_id == m.user.id || g.member_permissions(&m).manage_guild()
    });
    if ok { Ok(()) } else { Err(denied().into()) }
}

/// Server owner or Administrator (for actions that hand out arbitrary permissions, like restoring a backup).
pub async fn require_administrator(inv: &Invoker<'_>) -> Result<(), Error> {
    let denied = || UserError("You need Administrator for this.".into());
    let m = require_member(inv, inv.user.id).await.map_err(|e| if e.is::<UserError>() { denied().into() } else { e })?;
    let ok = inv.ctx.cache.guild(inv.guild_id).is_some_and(|g| g.owner_id == m.user.id || g.member_permissions(&m).administrator());
    if ok { Ok(()) } else { Err(denied().into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::staff::store::StaffSettings;

    fn facts(id: u64, top: u16) -> MemberFacts {
        MemberFacts { user_id: id, is_owner: false, permissions: Permissions::empty(), role_ids: vec![], top_role_position: top }
    }

    #[test]
    fn moderate() {
        let s = GuildSettings::defaults(1);
        assert!(!can_moderate(&facts(1, 5), &s, Permissions::BAN_MEMBERS));
        assert!(can_moderate(&MemberFacts { permissions: Permissions::BAN_MEMBERS, ..facts(1, 5) }, &s, Permissions::BAN_MEMBERS));
        assert!(can_moderate(&MemberFacts { role_ids: vec![42], ..facts(1, 5) }, &GuildSettings { mod_roles: vec![42], ..s.clone() }, Permissions::BAN_MEMBERS));
    }

    #[test]
    fn target() {
        let s = GuildSettings::defaults(1);
        let bot = facts(99, 10);
        assert_eq!(can_target(&facts(1, 5), None, &bot, &s), Ok(()));
        assert_eq!(can_target(&facts(1, 5), Some(&facts(1, 5)), &bot, &s), Err(Denied::TargetIsSelf));
        assert_eq!(can_target(&facts(1, 5), Some(&facts(2, 5)), &bot, &s), Err(Denied::TargetNotBelowYou));
        assert_eq!(can_target(&facts(1, 20), Some(&facts(2, 12)), &bot, &s), Err(Denied::TargetNotBelowBot));
        let prot = GuildSettings { protected_roles: vec![7], ..s.clone() };
        assert_eq!(can_target(&facts(1, 5), Some(&MemberFacts { role_ids: vec![7], ..facts(2, 1) }), &bot, &prot), Err(Denied::TargetProtected));
        let admin = MemberFacts { permissions: Permissions::ADMINISTRATOR, ..facts(1, 5) };
        assert_eq!(can_target(&admin, Some(&MemberFacts { role_ids: vec![7], ..facts(2, 1) }), &bot, &prot), Ok(()));
        assert_eq!(can_target(&facts(1, 5), Some(&MemberFacts { is_owner: true, ..facts(2, 1) }), &bot, &s), Err(Denied::TargetIsOwner));
    }

    // ErrorResponse/DiscordJsonError are non_exhaustive, so only the code check is testable.
    #[test]
    fn absent_only_on_unknown_member_codes() {
        assert!(is_unknown_member_code(10007));
        assert!(is_unknown_member_code(10013));
        assert!(!is_unknown_member_code(0));
        assert!(!is_unknown_member_code(20028)); // rate limit
        assert!(!is_absent(&serenity::Error::Other("x")));
    }

    #[test]
    fn unknown_ban_code_only() {
        assert!(is_unknown_ban_code(10026));
        assert!(!is_unknown_ban_code(10007));
        assert!(!is_unknown_ban(&serenity::Error::Other("x")));
    }

    fn ss(sub: u64) -> StaffSettings {
        StaffSettings { substaff_roles: vec![sub as i64], ..StaffSettings::defaults(1) }
    }
    fn helper(perms: Permissions) -> MemberFacts {
        MemberFacts { permissions: perms, role_ids: vec![50], ..facts(1, 5) }
    }
    const PERM: Permissions = Permissions::MODERATE_MEMBERS;

    #[test]
    fn substaff_raw_perm_refused() {
        let gs = GuildSettings::defaults(1);
        let r = gate(&helper(PERM), &gs, &ss(50), PERM, &gs.mod_roles, None, false);
        assert_eq!(r, Err(Denied::NotModerator.message().to_string()));
        // Even a session does not help a command that has no Standby mapping.
        assert!(gate(&helper(PERM), &gs, &ss(50), PERM, &gs.mod_roles, None, true).is_err());
    }

    #[test]
    fn non_staff_with_raw_perm_still_passes() {
        let gs = GuildSettings::defaults(1);
        let m = MemberFacts { permissions: PERM, ..facts(1, 5) };
        assert_eq!(gate(&m, &gs, &ss(50), PERM, &gs.mod_roles, None, false), Ok(()));
        assert_eq!(gate_view(&m, &gs, &ss(50), PERM), Ok(()));
    }

    #[test]
    fn substaff_views_but_cannot_mutate() {
        let gs = GuildSettings::defaults(1);
        let s = ss(50);
        let h = helper(Permissions::empty());
        assert_eq!(gate_view(&h, &gs, &s, PERM), Ok(()));
        assert!(gate(&h, &gs, &s, PERM, &gs.mod_roles, None, true).is_err());
        assert!(gate_view(&facts(2, 5), &gs, &s, PERM).is_err());
    }

    #[test]
    fn substaff_standby_allows_listed() {
        let gs = GuildSettings::defaults(1);
        let s = ss(50);
        assert_eq!(gate(&helper(Permissions::empty()), &gs, &s, PERM, &gs.mod_roles, Some((StandbyCmd::Warn, None)), true), Ok(()));
        assert_eq!(
            gate(&helper(Permissions::empty()), &gs, &s, PERM, &gs.mod_roles, Some((StandbyCmd::Kick, None)), true),
            Err("That command isn't allowed on Standby.".into())
        );
        assert_eq!(
            gate(&helper(Permissions::empty()), &gs, &s, PERM, &gs.mod_roles, Some((StandbyCmd::Warn, None)), false),
            Err("Standby isn't active. Start it with /standby on.".into())
        );
    }

    #[test]
    fn substaff_timeout_cap() {
        let gs = GuildSettings::defaults(1);
        let s = ss(50);
        let h = helper(Permissions::empty());
        assert_eq!(gate(&h, &gs, &s, PERM, &gs.mod_roles, Some((StandbyCmd::Timeout, Some(3600))), true), Ok(()));
        assert_eq!(
            gate(&h, &gs, &s, PERM, &gs.mod_roles, Some((StandbyCmd::Timeout, Some(3601))), true),
            Err("On Standby, timeouts can be at most 1 hour.".into())
        );
        // Defensive: a timeout call site that forgot the duration is refused.
        assert!(gate(&h, &gs, &s, PERM, &gs.mod_roles, Some((StandbyCmd::Timeout, None)), true).is_err());
    }

    #[test]
    fn mod_unaffected() {
        let gs = GuildSettings { mod_roles: vec![42], ..GuildSettings::defaults(1) };
        let m = MemberFacts { role_ids: vec![42, 50], ..facts(1, 5) };
        assert_eq!(gate(&m, &gs, &ss(50), PERM, &gs.mod_roles, None, false), Ok(()));
        assert_eq!(gate(&m, &gs, &ss(50), PERM, &gs.mod_roles, Some((StandbyCmd::Kick, None)), false), Ok(()));
        assert!(gate(&facts(1, 5), &gs, &ss(50), PERM, &gs.mod_roles, None, false).is_err());
    }

    #[test]
    fn exempt() {
        let prot = GuildSettings { protected_roles: vec![7], ..GuildSettings::defaults(1) };
        assert!(is_exempt_from_auto(&MemberFacts { role_ids: vec![7], ..facts(2, 1) }, &prot));
        assert!(!is_exempt_from_auto(&facts(2, 1), &prot));
    }
}
