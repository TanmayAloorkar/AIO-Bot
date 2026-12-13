//! Per-command role access (dashboard spec §6.5, §10.1–10.4).
use crate::changes::{record, roles, ChangeBy};
use crate::staff::logic::StandbyCmd;
use sqlx::PgPool;
use std::collections::HashMap;

/// A moderation command whose mod-role access can be narrowed. Lockdown is not here: mod roles never grant it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, poise::ChoiceParameter)]
pub enum CommandKey {
    #[name = "/warn"]
    Warn,
    #[name = "/timeout"]
    Timeout,
    #[name = "/untimeout"]
    Untimeout,
    #[name = "/kick"]
    Kick,
    #[name = "/ban"]
    Ban,
    #[name = "/tempban"]
    Tempban,
    #[name = "/unban"]
    Unban,
    #[name = "/purge"]
    Purge,
    #[name = "/voice mute"]
    VoiceMute,
    #[name = "/voice disconnect"]
    VoiceDisconnect,
    #[name = "/voice move"]
    VoiceMove,
    #[name = "/nick"]
    Nick,
    #[name = "/note add"]
    NoteAdd,
    #[name = "/note remove"]
    NoteRemove,
    #[name = "/case reason & remove"]
    CaseEdit,
    #[name = "/quarantine"]
    Quarantine,
}

impl CommandKey {
    pub const ALL: [CommandKey; 16] = [
        Self::Warn, Self::Timeout, Self::Untimeout, Self::Kick, Self::Ban, Self::Tempban, Self::Unban, Self::Purge,
        Self::VoiceMute, Self::VoiceDisconnect, Self::VoiceMove, Self::Nick, Self::NoteAdd, Self::NoteRemove, Self::CaseEdit, Self::Quarantine,
    ];

    pub fn token(self) -> &'static str {
        match self {
            Self::NoteAdd => "note_add",
            Self::NoteRemove => "note_remove",
            Self::CaseEdit => "case_edit",
            Self::Quarantine => "quarantine",
            k => k.standby().map(StandbyCmd::token).unwrap_or_default(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.token() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Warn => "/warn",
            Self::Timeout => "/timeout",
            Self::Untimeout => "/untimeout",
            Self::Kick => "/kick",
            Self::Ban => "/ban",
            Self::Tempban => "/tempban",
            Self::Unban => "/unban",
            Self::Purge => "/purge",
            Self::VoiceMute => "/voice mute",
            Self::VoiceDisconnect => "/voice disconnect",
            Self::VoiceMove => "/voice move",
            Self::Nick => "/nick",
            Self::NoteAdd => "/note add",
            Self::NoteRemove => "/note remove",
            Self::CaseEdit => "/case reason & remove",
            Self::Quarantine => "/quarantine",
        }
    }

    /// The Standby command this key shares, when Standby can grant it.
    pub fn standby(self) -> Option<StandbyCmd> {
        Some(match self {
            Self::Warn => StandbyCmd::Warn,
            Self::Timeout => StandbyCmd::Timeout,
            Self::Untimeout => StandbyCmd::Untimeout,
            Self::Kick => StandbyCmd::Kick,
            Self::Ban => StandbyCmd::Ban,
            Self::Tempban => StandbyCmd::Tempban,
            Self::Unban => StandbyCmd::Unban,
            Self::Purge => StandbyCmd::Purge,
            Self::VoiceMute => StandbyCmd::VoiceMute,
            Self::VoiceDisconnect => StandbyCmd::VoiceDisconnect,
            Self::VoiceMove => StandbyCmd::VoiceMove,
            Self::Nick => StandbyCmd::Nick,
            _ => return None,
        })
    }
}

impl From<StandbyCmd> for CommandKey {
    fn from(c: StandbyCmd) -> Self {
        Self::ALL.into_iter().find(|k| k.standby() == Some(c)).expect("every Standby command has a key")
    }
}

/// Saved overrides; a command with no entry uses every mod role.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides(pub HashMap<CommandKey, Vec<i64>>);

pub async fn load(db: &PgPool, guild: i64) -> sqlx::Result<Overrides> {
    let rows: Vec<(String, Vec<i64>)> = sqlx::query_as("SELECT command, roles FROM command_overrides WHERE guild_id = $1").bind(guild).fetch_all(db).await?;
    // Unknown stored commands are skipped.
    Ok(Overrides(rows.into_iter().filter_map(|(c, r)| CommandKey::parse(&c).map(|k| (k, r))).collect()))
}

fn show(r: Option<&Vec<i64>>) -> String {
    r.map_or("all mod roles".into(), |r| roles(r))
}

/// `None` puts the command back to every mod role.
pub async fn set(db: &PgPool, guild: i64, cmd: CommandKey, new: Option<Vec<i64>>, by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: Option<Vec<i64>> = sqlx::query_scalar("SELECT roles FROM command_overrides WHERE guild_id = $1 AND command = $2 FOR UPDATE")
        .bind(guild)
        .bind(cmd.token())
        .fetch_optional(&mut *tx)
        .await?;
    match &new {
        Some(r) => {
            sqlx::query("INSERT INTO command_overrides (guild_id, command, roles) VALUES ($1,$2,$3) ON CONFLICT (guild_id, command) DO UPDATE SET roles = $3, updated_at = now()")
                .bind(guild)
                .bind(cmd.token())
                .bind(r)
                .execute(&mut *tx)
                .await?;
        }
        None => {
            sqlx::query("DELETE FROM command_overrides WHERE guild_id = $1 AND command = $2").bind(guild).bind(cmd.token()).execute(&mut *tx).await?;
        }
    }
    let (a, b) = (show(old.as_ref()), show(new.as_ref()));
    if a != b {
        record(&mut tx, guild, by, "Permissions", &[(cmd.label(), a, b)]).await?;
    }
    tx.commit().await
}

/// The roles that may run `cmd`: its override kept to current mod roles, or every mod role.
pub fn roles_for(o: &Overrides, cmd: CommandKey, mod_roles: &[i64]) -> Vec<i64> {
    match o.0.get(&cmd) {
        Some(r) => r.iter().copied().filter(|x| mod_roles.contains(x)).collect(),
        None => mod_roles.to_vec(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::perms::{can_moderate_with, MemberFacts};
    use poise::serenity_prelude::Permissions;

    fn facts(perms: Permissions, roles: Vec<u64>) -> MemberFacts {
        MemberFacts { user_id: 1, is_owner: false, permissions: perms, role_ids: roles, top_role_position: 5 }
    }

    #[test]
    fn no_override_means_all_mod_roles() {
        assert_eq!(roles_for(&Overrides::default(), CommandKey::Warn, &[1, 2]), vec![1, 2]);
    }

    #[test]
    fn override_narrows_and_never_grants() {
        let o = Overrides([(CommandKey::Kick, vec![2, 9])].into_iter().collect());
        assert_eq!(roles_for(&o, CommandKey::Kick, &[1, 2]), vec![2]);
        assert_eq!(roles_for(&o, CommandKey::Ban, &[1, 2]), vec![1, 2]);
    }

    #[test]
    fn gate_paths() {
        let p = Permissions::KICK_MEMBERS;
        assert!(can_moderate_with(&facts(Permissions::empty(), vec![1]), p, &[1]));
        assert!(!can_moderate_with(&facts(Permissions::empty(), vec![1]), p, &[]));
        assert!(can_moderate_with(&facts(Permissions::KICK_MEMBERS, vec![]), p, &[]));
        assert!(can_moderate_with(&facts(Permissions::ADMINISTRATOR, vec![]), p, &[]));
    }

    #[test]
    fn tokens_roundtrip() {
        for k in CommandKey::ALL {
            assert_eq!(CommandKey::parse(k.token()), Some(k));
            assert!(k.label().starts_with('/'));
        }
        assert_eq!(CommandKey::from(crate::staff::logic::StandbyCmd::VoiceMute), CommandKey::VoiceMute);
    }
}
