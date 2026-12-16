//! Economy data: settings, wallets, the shop, inventories and activity checks.

use super::logic::{DAILY_WAIT_HOURS, MAX_BALANCE, MAX_SHOP_ITEMS, STREAK_KEEP_HOURS};
use crate::changes::{diff, record, Audited, ChangeBy};
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgConnection, PgPool};

pub const AREA: &str = "Economy";

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct EcoSettings {
    pub guild_id: i64,
    pub name: String,
    pub symbol: String,
    pub daily_amount: i32,
    pub daily_bonus: i32,
    pub daily_max_streak: i32,
    pub slots_max_bet: i32,
    /// Coins a trivia winner earns for each point of the question.
    pub trivia_per_point: i32,
    pub pay_enabled: bool,
}

const COLS: &str = "guild_id, name, symbol, daily_amount, daily_bonus, daily_max_streak, slots_max_bet, trivia_per_point, pay_enabled";

impl Audited for EcoSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("name", self.name.clone()),
            ("symbol", self.symbol.clone()),
            ("daily_amount", self.daily_amount.to_string()),
            ("daily_bonus", self.daily_bonus.to_string()),
            ("daily_max_streak", self.daily_max_streak.to_string()),
            ("slots_max_bet", self.slots_max_bet.to_string()),
            ("trivia_per_point", self.trivia_per_point.to_string()),
            ("pay_enabled", self.pay_enabled.to_string()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<EcoSettings> {
    sqlx::query("INSERT INTO eco_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM eco_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &EcoSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: EcoSettings = sqlx::query_as(&format!("SELECT {COLS} FROM eco_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE eco_settings SET name=$2, symbol=$3, daily_amount=$4, daily_bonus=$5, daily_max_streak=$6, slots_max_bet=$7, trivia_per_point=$8, pay_enabled=$9 WHERE guild_id=$1")
        .bind(s.guild_id)
        .bind(&s.name)
        .bind(&s.symbol)
        .bind(s.daily_amount)
        .bind(s.daily_bonus)
        .bind(s.daily_max_streak)
        .bind(s.slots_max_bet)
        .bind(s.trivia_per_point)
        .bind(s.pay_enabled)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- Wallets ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, sqlx::FromRow)]
pub struct Wallet {
    pub balance: i64,
    pub earned: i64,
    pub streak: i32,
}

pub async fn wallet(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Wallet> {
    Ok(sqlx::query_as("SELECT balance, earned, streak FROM eco_wallets WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).fetch_optional(db).await?.unwrap_or_default())
}

/// Adds money (at most up to the cap). `earned` also counts it toward the member's lifetime total. Returns the new balance.
async fn credit(c: &mut PgConnection, guild: i64, user: i64, amount: i64, earned: bool) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO eco_wallets (guild_id, user_id, balance, earned) VALUES ($1, $2, LEAST($3, $5), CASE WHEN $4 THEN $3 ELSE 0 END) \
         ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = LEAST(eco_wallets.balance + $3, $5), earned = eco_wallets.earned + CASE WHEN $4 THEN $3 ELSE 0 END RETURNING balance",
    )
    .bind(guild)
    .bind(user)
    .bind(amount)
    .bind(earned)
    .bind(MAX_BALANCE)
    .fetch_one(&mut *c)
    .await
}

/// Takes money only if the member has it. `None` when they don't.
async fn spend(c: &mut PgConnection, guild: i64, user: i64, amount: i64) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("UPDATE eco_wallets SET balance = balance - $3 WHERE guild_id = $1 AND user_id = $2 AND balance >= $3 RETURNING balance").bind(guild).bind(user).bind(amount).fetch_optional(&mut *c).await
}

/// Money earned (rewards, daily, trivia, activity checks).
pub async fn grant(db: &PgPool, guild: i64, user: i64, amount: i64) -> sqlx::Result<i64> {
    let mut c = db.acquire().await?;
    credit(&mut c, guild, user, amount, true).await
}

/// Staff take money; a wallet never goes below zero.
pub async fn take(db: &PgPool, guild: i64, user: i64, amount: i64) -> sqlx::Result<i64> {
    Ok(sqlx::query_scalar("UPDATE eco_wallets SET balance = GREATEST(balance - $3, 0) WHERE guild_id = $1 AND user_id = $2 RETURNING balance").bind(guild).bind(user).bind(amount).fetch_optional(db).await?.unwrap_or(0))
}

pub async fn set_balance(db: &PgPool, guild: i64, user: i64, amount: i64) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO eco_wallets (guild_id, user_id, balance) VALUES ($1,$2,$3) ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = $3").bind(guild).bind(user).bind(amount.clamp(0, MAX_BALANCE)).execute(db).await?;
    Ok(())
}

/// Member to member. `None` when the sender can't afford it.
pub async fn transfer(db: &PgPool, guild: i64, from: i64, to: i64, amount: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    let Some(left) = spend(&mut tx, guild, from, amount).await? else { return Ok(None) };
    credit(&mut tx, guild, to, amount, false).await?;
    tx.commit().await?;
    Ok(Some(left))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Daily {
    Claimed { amount: i64, streak: i32, balance: i64 },
    /// Seconds until the next claim.
    Wait(i64),
}

/// A daily claim: once every 20 hours; the streak keeps going if the last claim was under 48 hours ago.
pub async fn claim_daily(db: &PgPool, guild: i64, user: i64, now: DateTime<Utc>, pay: impl Fn(i32) -> i64) -> sqlx::Result<Daily> {
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO eco_wallets (guild_id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(guild).bind(user).execute(&mut *tx).await?;
    let (last, streak): (Option<DateTime<Utc>>, i32) = sqlx::query_as("SELECT last_daily, streak FROM eco_wallets WHERE guild_id = $1 AND user_id = $2 FOR UPDATE").bind(guild).bind(user).fetch_one(&mut *tx).await?;
    if let Some(l) = last {
        let ready = l + Duration::hours(DAILY_WAIT_HOURS);
        if now < ready {
            return Ok(Daily::Wait((ready - now).num_seconds().max(1)));
        }
    }
    let streak = if last.is_some_and(|l| now - l < Duration::hours(STREAK_KEEP_HOURS)) { streak + 1 } else { 1 };
    let amount = pay(streak);
    sqlx::query("UPDATE eco_wallets SET last_daily = $3, streak = $4 WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).bind(now).bind(streak).execute(&mut *tx).await?;
    let balance = credit(&mut tx, guild, user, amount, true).await?;
    tx.commit().await?;
    Ok(Daily::Claimed { amount, streak, balance })
}

/// A slots spin: the bet is taken and the winnings added in one step. `None` when the member can't cover the bet.
pub async fn play_slots(db: &PgPool, guild: i64, user: i64, bet: i64, paid: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    if spend(&mut tx, guild, user, bet).await?.is_none() {
        return Ok(None);
    }
    let balance = if paid > 0 { credit(&mut tx, guild, user, paid, false).await? } else { wallet_balance(&mut tx, guild, user).await? };
    tx.commit().await?;
    Ok(Some(balance))
}

async fn wallet_balance(c: &mut PgConnection, guild: i64, user: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT balance FROM eco_wallets WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).fetch_one(&mut *c).await
}

/// (user, balance), richest first.
pub async fn top(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<(i64, i64)>> {
    sqlx::query_as("SELECT user_id, balance FROM eco_wallets WHERE guild_id = $1 AND balance > 0 ORDER BY balance DESC, user_id LIMIT $2").bind(guild).bind(limit).fetch_all(db).await
}

// ---- Shop ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Item {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub description: String,
    pub price: i64,
    pub role_id: Option<i64>,
    pub stock: Option<i32>,
    pub enabled: bool,
}

const ITEM_COLS: &str = "id, guild_id, name, description, price, role_id, stock, enabled";

pub async fn items(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Item>> {
    sqlx::query_as(&format!("SELECT {ITEM_COLS} FROM eco_shop WHERE guild_id = $1 ORDER BY price, id")).bind(guild).fetch_all(db).await
}

/// By `#id` or by name (any case).
pub async fn find_item(db: &PgPool, guild: i64, what: &str) -> sqlx::Result<Option<Item>> {
    let what = what.trim();
    if let Some(id) = what.strip_prefix('#').and_then(|i| i.parse::<i64>().ok()) {
        return sqlx::query_as(&format!("SELECT {ITEM_COLS} FROM eco_shop WHERE guild_id = $1 AND id = $2")).bind(guild).bind(id).fetch_optional(db).await;
    }
    sqlx::query_as(&format!("SELECT {ITEM_COLS} FROM eco_shop WHERE guild_id = $1 AND lower(name) = lower($2)")).bind(guild).bind(what).fetch_optional(db).await
}

/// Adds an item, or replaces the one with that name. `None` when the shop is full.
pub async fn save_item(db: &PgPool, i: &Item, by: &ChangeBy) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("shop:{}", i.guild_id)).execute(&mut *tx).await?;
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM eco_shop WHERE guild_id = $1 AND lower(name) = lower($2)").bind(i.guild_id).bind(&i.name).fetch_optional(&mut *tx).await?;
    let id = match existing {
        Some(id) => {
            sqlx::query("UPDATE eco_shop SET name=$3, description=$4, price=$5, role_id=$6, stock=$7, enabled=$8 WHERE guild_id=$1 AND id=$2").bind(i.guild_id).bind(id).bind(&i.name).bind(&i.description).bind(i.price).bind(i.role_id).bind(i.stock).bind(i.enabled).execute(&mut *tx).await?;
            id
        }
        None => {
            let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM eco_shop WHERE guild_id = $1").bind(i.guild_id).fetch_one(&mut *tx).await?;
            if n >= MAX_SHOP_ITEMS {
                return Ok(None);
            }
            sqlx::query_scalar("INSERT INTO eco_shop (guild_id, name, description, price, role_id, stock, enabled) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id").bind(i.guild_id).bind(&i.name).bind(&i.description).bind(i.price).bind(i.role_id).bind(i.stock).bind(i.enabled).fetch_one(&mut *tx).await?
        }
    };
    record(&mut tx, i.guild_id, by, AREA, &[("shop_item", existing.map_or("—".into(), |_| i.name.clone()), format!("#{id} {} for {}", i.name, i.price))]).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn remove_item(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone: Option<String> = sqlx::query_scalar("DELETE FROM eco_shop WHERE guild_id = $1 AND id = $2 RETURNING name").bind(guild).bind(id).fetch_optional(&mut *tx).await?;
    let Some(name) = gone else { return Ok(false) };
    record(&mut tx, guild, by, AREA, &[("shop_item", name, "—".into())]).await?;
    tx.commit().await?;
    Ok(true)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Buy {
    Bought { item: Item, balance: i64 },
    NoFunds { price: i64 },
    SoldOut,
    Gone,
}

/// A purchase in one step: price taken, stock reduced, and (for things without a role) the item added to the inventory.
pub async fn buy(db: &PgPool, guild: i64, user: i64, item_id: i64) -> sqlx::Result<Buy> {
    let mut tx = db.begin().await?;
    let item: Option<Item> = sqlx::query_as(&format!("SELECT {ITEM_COLS} FROM eco_shop WHERE guild_id = $1 AND id = $2 AND enabled FOR UPDATE")).bind(guild).bind(item_id).fetch_optional(&mut *tx).await?;
    let Some(item) = item else { return Ok(Buy::Gone) };
    if item.stock == Some(0) {
        return Ok(Buy::SoldOut);
    }
    let Some(balance) = spend(&mut tx, guild, user, item.price).await? else { return Ok(Buy::NoFunds { price: item.price }) };
    if item.stock.is_some() {
        sqlx::query("UPDATE eco_shop SET stock = stock - 1 WHERE id = $1").bind(item.id).execute(&mut *tx).await?;
    }
    if item.role_id.is_none() {
        sqlx::query("INSERT INTO eco_inventory (guild_id, user_id, item_id, qty) VALUES ($1,$2,$3,1) ON CONFLICT (guild_id, user_id, item_id) DO UPDATE SET qty = eco_inventory.qty + 1").bind(guild).bind(user).bind(item.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Buy::Bought { item, balance })
}

/// Undoes a purchase whose role couldn't be given.
pub async fn refund(db: &PgPool, guild: i64, user: i64, item: &Item) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    credit(&mut tx, guild, user, item.price, false).await?;
    if item.stock.is_some() {
        sqlx::query("UPDATE eco_shop SET stock = stock + 1 WHERE id = $1").bind(item.id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

/// (item id, name, how many), by name.
pub async fn inventory(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Vec<(i64, String, i32)>> {
    sqlx::query_as("SELECT s.id, s.name, i.qty FROM eco_inventory i JOIN eco_shop s ON s.id = i.item_id WHERE i.guild_id = $1 AND i.user_id = $2 ORDER BY s.name").bind(guild).bind(user).fetch_all(db).await
}

/// Uses up one of an item. True when the member had one.
pub async fn use_item(db: &PgPool, guild: i64, user: i64, item_id: i64) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let qty: Option<i32> = sqlx::query_scalar("SELECT qty FROM eco_inventory WHERE guild_id = $1 AND user_id = $2 AND item_id = $3 FOR UPDATE").bind(guild).bind(user).bind(item_id).fetch_optional(&mut *tx).await?;
    let Some(qty) = qty else { return Ok(false) };
    if qty <= 1 {
        sqlx::query("DELETE FROM eco_inventory WHERE guild_id = $1 AND user_id = $2 AND item_id = $3").bind(guild).bind(user).bind(item_id).execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE eco_inventory SET qty = qty - 1 WHERE guild_id = $1 AND user_id = $2 AND item_id = $3").bind(guild).bind(user).bind(item_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(true)
}

// ---- Activity checks ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Check {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub reward: i32,
    pub ends_at: DateTime<Utc>,
    pub resolved: bool,
}

const CHECK_COLS: &str = "id, guild_id, channel_id, message_id, reward, ends_at, resolved";

pub async fn start_check(db: &PgPool, guild: i64, channel: i64, reward: i32, ends: DateTime<Utc>) -> sqlx::Result<i64> {
    sqlx::query_scalar("INSERT INTO eco_checks (guild_id, channel_id, reward, ends_at) VALUES ($1,$2,$3,$4) RETURNING id").bind(guild).bind(channel).bind(reward).bind(ends).fetch_one(db).await
}

pub async fn set_check_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE eco_checks SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

pub async fn drop_check(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM eco_checks WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

pub async fn check(db: &PgPool, id: i64) -> sqlx::Result<Option<Check>> {
    sqlx::query_as(&format!("SELECT {CHECK_COLS} FROM eco_checks WHERE id = $1")).bind(id).fetch_optional(db).await
}

/// Checks whose time is up.
pub async fn due_checks(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<Vec<Check>> {
    sqlx::query_as(&format!("SELECT {CHECK_COLS} FROM eco_checks WHERE NOT resolved AND ends_at <= $1 ORDER BY ends_at LIMIT 10")).bind(now).fetch_all(db).await
}

/// A member's check-in: pays the reward once, only while the check is open. `None` when it didn't count; else the new balance.
pub async fn check_in(db: &PgPool, id: i64, guild: i64, user: i64) -> sqlx::Result<Option<(i64, i64)>> {
    let mut tx = db.begin().await?;
    let reward: Option<i32> = sqlx::query_scalar("SELECT reward FROM eco_checks WHERE id = $1 AND guild_id = $2 AND NOT resolved AND ends_at > now()").bind(id).bind(guild).fetch_optional(&mut *tx).await?;
    let Some(reward) = reward else { return Ok(None) };
    let new = sqlx::query("INSERT INTO eco_check_claims (check_id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(id).bind(user).execute(&mut *tx).await?.rows_affected();
    if new == 0 {
        return Ok(None);
    }
    let balance = credit(&mut tx, guild, user, i64::from(reward), true).await?;
    tx.commit().await?;
    Ok(Some((i64::from(reward), balance)))
}

/// Closes a check once; true for the one caller that did.
pub async fn claim_close(db: &PgPool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE eco_checks SET resolved = true WHERE id = $1 AND NOT resolved").bind(id).execute(db).await?.rows_affected() > 0)
}

pub async fn check_count(db: &PgPool, id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM eco_check_claims WHERE check_id = $1").bind(id).fetch_one(db).await
}

pub async fn prune_checks(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM eco_checks WHERE resolved AND ends_at < now() - interval '30 days'").execute(db).await?;
    Ok(())
}
