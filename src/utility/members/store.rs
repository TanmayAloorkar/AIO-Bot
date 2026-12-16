//! Member settings and count channels, every change recorded in the settings change log.

use crate::changes::{channels, opt, record, roles, Audited, ChangeBy};
use sqlx::PgPool;

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct MemberSettings {
    pub guild_id: i64,
    pub welcome_enabled: bool,
    pub welcome_channel: Option<i64>,
    pub welcome_embed: bool,
    pub welcome_title: String,
    pub welcome_text: String,
    pub welcome_colour: i32,
    pub welcome_image: String,
    pub welcome_button_label: String,
    pub welcome_button_url: String,
    pub welcome_dm: bool,
    pub welcome_thumbnail: bool,
    pub welcome_footer: String,
    pub goodbye_enabled: bool,
    pub goodbye_channel: Option<i64>,
    pub goodbye_embed: bool,
    pub goodbye_text: String,
    pub autoroles_humans: Vec<i64>,
    pub autoroles_bots: Vec<i64>,
}

const COLUMNS: &str = "guild_id, welcome_enabled, welcome_channel, welcome_embed, welcome_title, welcome_text, welcome_colour, welcome_image, welcome_button_label, welcome_button_url, welcome_dm, welcome_thumbnail, welcome_footer, goodbye_enabled, goodbye_channel, goodbye_embed, goodbye_text, autoroles_humans, autoroles_bots";

pub async fn get(db: &PgPool, guild: i64) -> sqlx::Result<MemberSettings> {
    sqlx::query("INSERT INTO member_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM member_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save(db: &PgPool, s: &MemberSettings, by: &ChangeBy) -> sqlx::Result<()> {
    get(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: MemberSettings = sqlx::query_as(&format!("SELECT {COLUMNS} FROM member_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query(
        "UPDATE member_settings SET welcome_enabled=$2, welcome_channel=$3, welcome_embed=$4, welcome_title=$5, welcome_text=$6, welcome_colour=$7, \
         welcome_image=$8, welcome_button_label=$9, welcome_button_url=$10, welcome_dm=$11, goodbye_enabled=$12, goodbye_channel=$13, goodbye_embed=$14, \
         goodbye_text=$15, autoroles_humans=$16, autoroles_bots=$17, welcome_thumbnail=$18, welcome_footer=$19, updated_at=now() WHERE guild_id=$1",
    )
    .bind(s.guild_id)
    .bind(s.welcome_enabled)
    .bind(s.welcome_channel)
    .bind(s.welcome_embed)
    .bind(&s.welcome_title)
    .bind(&s.welcome_text)
    .bind(s.welcome_colour)
    .bind(&s.welcome_image)
    .bind(&s.welcome_button_label)
    .bind(&s.welcome_button_url)
    .bind(s.welcome_dm)
    .bind(s.goodbye_enabled)
    .bind(s.goodbye_channel)
    .bind(s.goodbye_embed)
    .bind(&s.goodbye_text)
    .bind(&s.autoroles_humans)
    .bind(&s.autoroles_bots)
    .bind(s.welcome_thumbnail)
    .bind(&s.welcome_footer)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, s.guild_id, by, MemberSettings::AREA, &crate::changes::diff(&old, s)).await?;
    tx.commit().await
}

impl Audited for MemberSettings {
    const AREA: &'static str = "Members";
    fn fields(&self) -> Vec<(&'static str, String)> {
        let ch = |c: Option<i64>| c.map_or("—".into(), |c| channels(&[c]));
        vec![
            ("welcome_enabled", self.welcome_enabled.to_string()),
            ("welcome_channel", ch(self.welcome_channel)),
            ("welcome_embed", self.welcome_embed.to_string()),
            ("welcome_title", self.welcome_title.clone()),
            ("welcome_text", self.welcome_text.clone()),
            ("welcome_colour", format!("#{:06x}", self.welcome_colour)),
            ("welcome_image", self.welcome_image.clone()),
            ("welcome_button_label", self.welcome_button_label.clone()),
            ("welcome_button_url", self.welcome_button_url.clone()),
            ("welcome_dm", self.welcome_dm.to_string()),
            ("welcome_thumbnail", self.welcome_thumbnail.to_string()),
            ("welcome_footer", self.welcome_footer.clone()),
            ("goodbye_enabled", self.goodbye_enabled.to_string()),
            ("goodbye_channel", ch(self.goodbye_channel)),
            ("goodbye_embed", self.goodbye_embed.to_string()),
            ("goodbye_text", self.goodbye_text.clone()),
            ("autoroles_humans", roles(&self.autoroles_humans)),
            ("autoroles_bots", roles(&self.autoroles_bots)),
        ]
    }
}

/// A voice channel whose name shows a live count.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Counter {
    pub channel_id: i64,
    /// `all`, `humans`, `bots` or `boosts`.
    pub kind: String,
    pub template: String,
}

pub async fn counters(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Counter>> {
    sqlx::query_as("SELECT channel_id, kind, template FROM member_counters WHERE guild_id = $1 ORDER BY channel_id").bind(guild).fetch_all(db).await
}

pub async fn all_counters(db: &PgPool) -> sqlx::Result<Vec<(i64, Counter)>> {
    let rows: Vec<(i64, i64, String, String)> = sqlx::query_as("SELECT guild_id, channel_id, kind, template FROM member_counters").fetch_all(db).await?;
    Ok(rows.into_iter().map(|(g, c, k, t)| (g, Counter { channel_id: c, kind: k, template: t })).collect())
}

pub async fn add_counter(db: &PgPool, guild: i64, c: &Counter, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let added = sqlx::query("INSERT INTO member_counters (guild_id, channel_id, kind, template) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(guild)
        .bind(c.channel_id)
        .bind(&c.kind)
        .bind(&c.template)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0;
    if added {
        record(&mut tx, guild, by, "Members", &[("count channel", "—".into(), format!("<#{}> ({}: {})", c.channel_id, c.kind, c.template))]).await?;
    }
    tx.commit().await?;
    Ok(added)
}

pub async fn remove_counter(db: &PgPool, guild: i64, channel: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone = sqlx::query("DELETE FROM member_counters WHERE guild_id = $1 AND channel_id = $2").bind(guild).bind(channel).execute(&mut *tx).await?.rows_affected() > 0;
    if gone {
        record(&mut tx, guild, by, "Members", &[("count channel", opt(Some(format!("<#{channel}>"))), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(gone)
}

/// Removed without a change-log line: the channel was deleted in Discord.
pub async fn drop_counter(db: &PgPool, guild: i64, channel: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM member_counters WHERE guild_id = $1 AND channel_id = $2").bind(guild).bind(channel).execute(db).await?;
    Ok(())
}

/// Members whose last join used an invite from `inviter`, oldest id first.
pub async fn invited_by(db: &PgPool, guild: i64, inviter: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM protection_invites WHERE guild_id = $1 AND inviter_id = $2 ORDER BY user_id").bind(guild).bind(inviter).fetch_all(db).await
}

/// Inviters with the most joins, each with the members they brought.
pub async fn top_inviters(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<(i64, Vec<i64>)>> {
    sqlx::query_as(
        "SELECT inviter_id, array_agg(user_id ORDER BY user_id) FROM protection_invites WHERE guild_id = $1 AND inviter_id IS NOT NULL \
         GROUP BY inviter_id ORDER BY count(*) DESC, inviter_id LIMIT $2",
    )
    .bind(guild)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Who invited `user` on their last join.
pub async fn inviter_of(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Option<i64>> {
    Ok(sqlx::query_scalar::<_, Option<i64>>("SELECT inviter_id FROM protection_invites WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).fetch_optional(db).await?.flatten())
}
