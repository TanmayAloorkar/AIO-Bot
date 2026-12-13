//! Role menus, responses and sticky notes, every change recorded in the settings change log.

use crate::changes::{channels, diff, record, roles, Audited, ChangeBy};
use sqlx::PgPool;

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Menu {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    /// `buttons`, `select` or `reactions`.
    pub kind: String,
    /// `any` or `one`.
    pub mode: String,
    pub channel_id: Option<i64>,
    pub message_id: Option<i64>,
    pub title: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct MenuRole {
    pub role_id: i64,
    pub emoji: String,
}

const MENU_COLS: &str = "id, guild_id, name, kind, mode, channel_id, message_id, title, text";

impl Audited for Menu {
    const AREA: &'static str = "Role menus";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("name", self.name.clone()),
            ("kind", self.kind.clone()),
            ("mode", self.mode.clone()),
            ("channel", self.channel_id.map_or("—".into(), |c| channels(&[c]))),
            ("title", self.title.clone()),
            ("text", self.text.clone()),
        ]
    }
}

pub async fn menus(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Menu>> {
    sqlx::query_as(&format!("SELECT {MENU_COLS} FROM role_menus WHERE guild_id = $1 ORDER BY id")).bind(guild).fetch_all(db).await
}

pub async fn get_menu(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<Option<Menu>> {
    sqlx::query_as(&format!("SELECT {MENU_COLS} FROM role_menus WHERE guild_id = $1 AND id = $2")).bind(guild).bind(id).fetch_optional(db).await
}

pub async fn menu_by_name(db: &PgPool, guild: i64, name: &str) -> sqlx::Result<Option<Menu>> {
    sqlx::query_as(&format!("SELECT {MENU_COLS} FROM role_menus WHERE guild_id = $1 AND name = $2")).bind(guild).bind(name).fetch_optional(db).await
}

/// A menu by id from any guild, for button presses (the message carries only the id).
pub async fn menu_any(db: &PgPool, id: i64) -> sqlx::Result<Option<Menu>> {
    sqlx::query_as(&format!("SELECT {MENU_COLS} FROM role_menus WHERE id = $1")).bind(id).fetch_optional(db).await
}

/// The menu a posted message belongs to (reaction menus).
pub async fn menu_of_message(db: &PgPool, message: i64) -> sqlx::Result<Option<Menu>> {
    sqlx::query_as(&format!("SELECT {MENU_COLS} FROM role_menus WHERE message_id = $1")).bind(message).fetch_optional(db).await
}

pub async fn menu_roles(db: &PgPool, menu: i64) -> sqlx::Result<Vec<MenuRole>> {
    sqlx::query_as("SELECT role_id, emoji FROM role_menu_roles WHERE menu_id = $1 ORDER BY position, role_id").bind(menu).fetch_all(db).await
}

fn role_list(r: &[MenuRole]) -> String {
    roles(&r.iter().map(|m| m.role_id).collect::<Vec<_>>())
}

/// Inserts (`id == 0`) or updates a menu and replaces its roles. Returns the id.
pub async fn save_menu(db: &PgPool, m: &Menu, rs: &[MenuRole], by: &ChangeBy) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let old: Option<Menu> = if m.id == 0 { None } else { sqlx::query_as(&format!("SELECT {MENU_COLS} FROM role_menus WHERE id = $1 AND guild_id = $2 FOR UPDATE")).bind(m.id).bind(m.guild_id).fetch_optional(&mut *tx).await? };
    if m.id != 0 && old.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    let (id, old_roles) = match &old {
        Some(o) => {
            sqlx::query("UPDATE role_menus SET name=$2, kind=$3, mode=$4, channel_id=$5, title=$6, text=$7 WHERE id=$1")
                .bind(o.id)
                .bind(&m.name)
                .bind(&m.kind)
                .bind(&m.mode)
                .bind(m.channel_id)
                .bind(&m.title)
                .bind(&m.text)
                .execute(&mut *tx)
                .await?;
            let r: Vec<MenuRole> = sqlx::query_as("SELECT role_id, emoji FROM role_menu_roles WHERE menu_id = $1 ORDER BY position, role_id").bind(o.id).fetch_all(&mut *tx).await?;
            (o.id, r)
        }
        None => {
            let id: i64 = sqlx::query_scalar("INSERT INTO role_menus (guild_id, name, kind, mode, channel_id, title, text) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id")
                .bind(m.guild_id)
                .bind(&m.name)
                .bind(&m.kind)
                .bind(&m.mode)
                .bind(m.channel_id)
                .bind(&m.title)
                .bind(&m.text)
                .fetch_one(&mut *tx)
                .await?;
            (id, vec![])
        }
    };
    sqlx::query("DELETE FROM role_menu_roles WHERE menu_id = $1").bind(id).execute(&mut *tx).await?;
    for (i, r) in rs.iter().enumerate() {
        sqlx::query("INSERT INTO role_menu_roles (menu_id, role_id, emoji, position) VALUES ($1,$2,$3,$4)").bind(id).bind(r.role_id).bind(&r.emoji).bind(i as i32).execute(&mut *tx).await?;
    }
    let mut rows = match &old {
        Some(o) => diff(o, m),
        None => vec![("menu", "—".to_string(), format!("{} ({})", m.name, m.kind))],
    };
    if old_roles != rs {
        rows.push(("roles", role_list(&old_roles), role_list(rs)));
    }
    record(&mut tx, m.guild_id, by, Menu::AREA, &rows).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn clear_menu_message(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE role_menus SET message_id = NULL WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

pub async fn set_menu_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE role_menus SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

pub async fn delete_menu(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let old: Option<Menu> = sqlx::query_as(&format!("DELETE FROM role_menus WHERE id = $1 AND guild_id = $2 RETURNING {MENU_COLS}")).bind(id).bind(guild).fetch_optional(&mut *tx).await?;
    if let Some(o) = &old {
        record(&mut tx, guild, by, Menu::AREA, &[("menu", o.name.clone(), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(old.is_some())
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Response {
    pub id: i64,
    pub guild_id: i64,
    /// `command`, `keyword` or `tag`.
    pub kind: String,
    pub trigger: String,
    /// `contains`, `exact` or `starts` (keywords only).
    pub matching: String,
    pub text: String,
    pub embed: bool,
    pub title: String,
    pub colour: i32,
    pub reply: bool,
    pub delete_trigger: bool,
    pub cooldown_secs: i32,
    pub channels: Vec<i64>,
    pub roles: Vec<i64>,
    pub enabled: bool,
    pub uses: i64,
}

const RESP_COLS: &str = "id, guild_id, kind, trigger, matching, text, embed, title, colour, reply, delete_trigger, cooldown_secs, channels, roles, enabled, uses";

impl Audited for Response {
    const AREA: &'static str = "Responses";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("trigger", self.trigger.clone()),
            ("matching", self.matching.clone()),
            ("text", self.text.clone()),
            ("embed", self.embed.to_string()),
            ("title", self.title.clone()),
            ("colour", format!("#{:06x}", self.colour)),
            ("reply", self.reply.to_string()),
            ("delete_trigger", self.delete_trigger.to_string()),
            ("cooldown_secs", self.cooldown_secs.to_string()),
            ("channels", channels(&self.channels)),
            ("roles", roles(&self.roles)),
            ("enabled", self.enabled.to_string()),
        ]
    }
}

pub async fn responses(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Response>> {
    sqlx::query_as(&format!("SELECT {RESP_COLS} FROM responses WHERE guild_id = $1 ORDER BY kind, trigger")).bind(guild).fetch_all(db).await
}

pub async fn get_response(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<Option<Response>> {
    sqlx::query_as(&format!("SELECT {RESP_COLS} FROM responses WHERE guild_id = $1 AND id = $2")).bind(guild).bind(id).fetch_optional(db).await
}

pub async fn response_by_trigger(db: &PgPool, guild: i64, kind: &str, trigger: &str) -> sqlx::Result<Option<Response>> {
    sqlx::query_as(&format!("SELECT {RESP_COLS} FROM responses WHERE guild_id = $1 AND kind = $2 AND trigger = $3")).bind(guild).bind(kind).bind(trigger).fetch_optional(db).await
}

/// Inserts (`id == 0`) or updates a response. Returns the id.
pub async fn save_response(db: &PgPool, r: &Response, by: &ChangeBy) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let old: Option<Response> = if r.id == 0 { None } else { sqlx::query_as(&format!("SELECT {RESP_COLS} FROM responses WHERE id = $1 AND guild_id = $2 FOR UPDATE")).bind(r.id).bind(r.guild_id).fetch_optional(&mut *tx).await? };
    if r.id != 0 && old.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    let id = match &old {
        Some(o) => {
            sqlx::query(
                "UPDATE responses SET trigger=$2, matching=$3, text=$4, embed=$5, title=$6, colour=$7, reply=$8, delete_trigger=$9, cooldown_secs=$10, channels=$11, roles=$12, enabled=$13 WHERE id=$1",
            )
            .bind(o.id)
            .bind(&r.trigger)
            .bind(&r.matching)
            .bind(&r.text)
            .bind(r.embed)
            .bind(&r.title)
            .bind(r.colour)
            .bind(r.reply)
            .bind(r.delete_trigger)
            .bind(r.cooldown_secs)
            .bind(&r.channels)
            .bind(&r.roles)
            .bind(r.enabled)
            .execute(&mut *tx)
            .await?;
            o.id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO responses (guild_id, kind, trigger, matching, text, embed, title, colour, reply, delete_trigger, cooldown_secs, channels, roles, enabled) \
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) ON CONFLICT (guild_id, kind, trigger) DO UPDATE SET text = EXCLUDED.text RETURNING id",
            )
            .bind(r.guild_id)
            .bind(&r.kind)
            .bind(&r.trigger)
            .bind(&r.matching)
            .bind(&r.text)
            .bind(r.embed)
            .bind(&r.title)
            .bind(r.colour)
            .bind(r.reply)
            .bind(r.delete_trigger)
            .bind(r.cooldown_secs)
            .bind(&r.channels)
            .bind(&r.roles)
            .bind(r.enabled)
            .fetch_one(&mut *tx)
            .await?
        }
    };
    let rows = match &old {
        Some(o) => diff(o, r),
        None => vec![("response", "—".to_string(), format!("{} {}", r.kind, r.trigger))],
    };
    record(&mut tx, r.guild_id, by, Response::AREA, &rows).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn delete_response(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let old: Option<(String, String)> = sqlx::query_as("DELETE FROM responses WHERE id = $1 AND guild_id = $2 RETURNING kind, trigger").bind(id).bind(guild).fetch_optional(&mut *tx).await?;
    if let Some((k, t)) = &old {
        record(&mut tx, guild, by, Response::AREA, &[("response", format!("{k} {t}"), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(old.is_some())
}

pub async fn bump_uses(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE responses SET uses = uses + 1 WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

pub async fn prefix(db: &PgPool, guild: i64) -> sqlx::Result<String> {
    Ok(sqlx::query_scalar("SELECT prefix FROM response_settings WHERE guild_id = $1").bind(guild).fetch_optional(db).await?.unwrap_or_else(|| "!".into()))
}

pub async fn set_prefix(db: &PgPool, guild: i64, new: &str, by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: String = sqlx::query_scalar("SELECT prefix FROM response_settings WHERE guild_id = $1 FOR UPDATE").bind(guild).fetch_optional(&mut *tx).await?.unwrap_or_else(|| "!".into());
    sqlx::query("INSERT INTO response_settings (guild_id, prefix) VALUES ($1,$2) ON CONFLICT (guild_id) DO UPDATE SET prefix = EXCLUDED.prefix").bind(guild).bind(new).execute(&mut *tx).await?;
    if old != new {
        record(&mut tx, guild, by, Response::AREA, &[("command prefix", old, new.to_string())]).await?;
    }
    tx.commit().await
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Sticky {
    pub guild_id: i64,
    pub channel_id: i64,
    pub text: String,
    pub embed: bool,
    pub title: String,
    pub colour: i32,
    pub message_id: Option<i64>,
}

impl Audited for Sticky {
    const AREA: &'static str = "Sticky notes";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![("text", self.text.clone()), ("embed", self.embed.to_string()), ("title", self.title.clone()), ("colour", format!("#{:06x}", self.colour))]
    }
}

const STICKY_COLS: &str = "guild_id, channel_id, text, embed, title, colour, message_id";

pub async fn stickies(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Sticky>> {
    sqlx::query_as(&format!("SELECT {STICKY_COLS} FROM stickies WHERE guild_id = $1 ORDER BY channel_id")).bind(guild).fetch_all(db).await
}

pub async fn get_sticky(db: &PgPool, channel: i64) -> sqlx::Result<Option<Sticky>> {
    sqlx::query_as(&format!("SELECT {STICKY_COLS} FROM stickies WHERE channel_id = $1")).bind(channel).fetch_optional(db).await
}

pub async fn save_sticky(db: &PgPool, s: &Sticky, by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: Option<Sticky> = sqlx::query_as(&format!("SELECT {STICKY_COLS} FROM stickies WHERE guild_id = $1 AND channel_id = $2 FOR UPDATE")).bind(s.guild_id).bind(s.channel_id).fetch_optional(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO stickies (guild_id, channel_id, text, embed, title, colour) VALUES ($1,$2,$3,$4,$5,$6) \
         ON CONFLICT (guild_id, channel_id) DO UPDATE SET text=EXCLUDED.text, embed=EXCLUDED.embed, title=EXCLUDED.title, colour=EXCLUDED.colour",
    )
    .bind(s.guild_id)
    .bind(s.channel_id)
    .bind(&s.text)
    .bind(s.embed)
    .bind(&s.title)
    .bind(s.colour)
    .execute(&mut *tx)
    .await?;
    let rows = match &old {
        Some(o) => diff(o, s),
        None => vec![("sticky", "—".to_string(), channels(&[s.channel_id]))],
    };
    record(&mut tx, s.guild_id, by, Sticky::AREA, &rows).await?;
    tx.commit().await
}

pub async fn set_sticky_message(db: &PgPool, guild: i64, channel: i64, message: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("UPDATE stickies SET message_id = $3 WHERE guild_id = $1 AND channel_id = $2").bind(guild).bind(channel).bind(message).execute(db).await?;
    Ok(())
}

pub async fn delete_sticky(db: &PgPool, guild: i64, channel: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone = sqlx::query("DELETE FROM stickies WHERE guild_id = $1 AND channel_id = $2").bind(guild).bind(channel).execute(&mut *tx).await?.rows_affected() > 0;
    if gone {
        record(&mut tx, guild, by, Sticky::AREA, &[("sticky", channels(&[channel]), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(gone)
}
