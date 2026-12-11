use super::rules::{RuleAction, RuleConfig, RuleKind, WordEntry, WordKind};
use sqlx::{PgPool, Row};

pub async fn get_rules(db: &PgPool, guild: i64) -> Result<Vec<RuleConfig>, sqlx::Error> {
    let rows = sqlx::query("SELECT kind, enabled, action, timeout_secs, threshold, window_secs, percent, extra, ignored_roles, ignored_channels FROM automod_rules WHERE guild_id = $1")
        .bind(guild)
        .fetch_all(db)
        .await?;
    let mut saved = Vec::new();
    for r in rows {
        // Rows with an unknown kind/action fall back to defaults.
        let (Ok(kind), Ok(action)) = (r.get::<String, _>("kind").parse::<RuleKind>(), r.get::<String, _>("action").parse::<RuleAction>()) else { continue };
        saved.push(RuleConfig {
            kind,
            action,
            enabled: r.get("enabled"),
            timeout_secs: r.get("timeout_secs"),
            threshold: r.get("threshold"),
            window_secs: r.get("window_secs"),
            percent: r.get("percent"),
            extra: r.get("extra"),
            ignored_roles: r.get("ignored_roles"),
            ignored_channels: r.get("ignored_channels"),
        });
    }
    Ok(RuleKind::ALL.iter().map(|k| saved.iter().find(|c| c.kind == *k).cloned().unwrap_or_else(|| k.defaults())).collect())
}

pub async fn save_rule(db: &PgPool, guild: i64, c: &RuleConfig, by: &crate::changes::ChangeBy) -> Result<(), sqlx::Error> {
    // The stored rule (or its defaults) is the "before" for the change log.
    let old = get_rules(db, guild).await?.into_iter().find(|r| r.kind == c.kind).unwrap_or_else(|| c.kind.defaults());
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO automod_rules (guild_id, kind, enabled, action, timeout_secs, threshold, window_secs, percent, extra, ignored_roles, ignored_channels) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT (guild_id, kind) DO UPDATE SET enabled=$3, action=$4, timeout_secs=$5, \
         threshold=$6, window_secs=$7, percent=$8, extra=$9, ignored_roles=$10, ignored_channels=$11, updated_at=now()",
    )
    .bind(guild)
    .bind(c.kind.as_str())
    .bind(c.enabled)
    .bind(c.action.as_str())
    .bind(c.timeout_secs)
    .bind(c.threshold)
    .bind(c.window_secs)
    .bind(c.percent)
    .bind(c.extra)
    .bind(&c.ignored_roles)
    .bind(&c.ignored_channels)
    .execute(&mut *tx)
    .await?;
    let area = format!("AutoMod // {}", c.kind.as_str());
    crate::changes::record(&mut tx, guild, by, &area, &crate::changes::diff(&old, c)).await?;
    tx.commit().await
}

pub async fn list_words(db: &PgPool, guild: i64) -> Result<Vec<WordEntry>, sqlx::Error> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT kind, pattern FROM automod_words WHERE guild_id = $1 ORDER BY kind, pattern").bind(guild).fetch_all(db).await?;
    Ok(rows.into_iter().filter_map(|(k, pattern)| Some(WordEntry { kind: k.parse::<WordKind>().ok()?, pattern })).collect())
}

pub async fn add_words(db: &PgPool, guild: i64, words: &[WordEntry], by: &crate::changes::ChangeBy) -> Result<usize, sqlx::Error> {
    let mut tx = db.begin().await?;
    let mut n = 0;
    for w in words {
        let added = sqlx::query("INSERT INTO automod_words (guild_id, kind, pattern) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(guild)
            .bind(w.kind.as_str())
            .bind(&w.pattern)
            .execute(&mut *tx)
            .await?
            .rows_affected() as usize;
        if added > 0 {
            crate::changes::record(&mut tx, guild, by, "AutoMod // words", &[("word", "—".into(), w.pattern.clone())]).await?;
        }
        n += added;
    }
    tx.commit().await?;
    Ok(n)
}

pub async fn remove_words(db: &PgPool, guild: i64, words: &[WordEntry], by: &crate::changes::ChangeBy) -> Result<usize, sqlx::Error> {
    let mut tx = db.begin().await?;
    let mut n = 0;
    for w in words {
        let removed = sqlx::query("DELETE FROM automod_words WHERE guild_id=$1 AND kind=$2 AND pattern=$3")
            .bind(guild)
            .bind(w.kind.as_str())
            .bind(&w.pattern)
            .execute(&mut *tx)
            .await?
            .rows_affected() as usize;
        if removed > 0 {
            crate::changes::record(&mut tx, guild, by, "AutoMod // words", &[("word", w.pattern.clone(), "—".into())]).await?;
        }
        n += removed;
    }
    tx.commit().await?;
    Ok(n)
}

pub async fn list_sites(db: &PgPool, guild: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT site FROM automod_sites WHERE guild_id = $1 ORDER BY site").bind(guild).fetch_all(db).await
}

pub async fn add_site(db: &PgPool, guild: i64, site: &str, by: &crate::changes::ChangeBy) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    let added = sqlx::query("INSERT INTO automod_sites (guild_id, site) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(guild).bind(site).execute(&mut *tx).await?.rows_affected() > 0;
    if added {
        crate::changes::record(&mut tx, guild, by, "AutoMod // links", &[("allowed site", "—".into(), site.to_string())]).await?;
    }
    tx.commit().await?;
    Ok(added)
}

pub async fn remove_site(db: &PgPool, guild: i64, site: &str, by: &crate::changes::ChangeBy) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    let removed = sqlx::query("DELETE FROM automod_sites WHERE guild_id=$1 AND site=$2").bind(guild).bind(site).execute(&mut *tx).await?.rows_affected() > 0;
    if removed {
        crate::changes::record(&mut tx, guild, by, "AutoMod // links", &[("allowed site", site.to_string(), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(removed)
}

/// Replaces the whole stored list.
pub async fn save_scam_domains(db: &PgPool, domains: &[String]) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM automod_scam_domains").execute(&mut *tx).await?;
    sqlx::query("INSERT INTO automod_scam_domains (domain) SELECT DISTINCT unnest($1::text[])").bind(domains).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn load_scam_domains(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT domain FROM automod_scam_domains ORDER BY domain").fetch_all(db).await
}

/// Counts one action for each rule that fired, on `day` (dashboard overview, kept 90 days).
pub async fn count_hit(db: &PgPool, guild: i64, kinds: &[RuleKind], day: chrono::NaiveDate) -> Result<(), sqlx::Error> {
    for k in kinds {
        sqlx::query("INSERT INTO automod_hits (guild_id, day, kind, hits) VALUES ($1,$2,$3,1) ON CONFLICT (guild_id, day, kind) DO UPDATE SET hits = automod_hits.hits + 1")
            .bind(guild)
            .bind(day)
            .bind(k.as_str())
            .execute(db)
            .await?;
    }
    Ok(())
}

/// Drops counts from before `before`.
pub async fn prune_hits(db: &PgPool, before: chrono::NaiveDate) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM automod_hits WHERE day < $1").bind(before).execute(db).await?.rows_affected())
}
