//! Economy cores (shared by the slash commands and the dashboard) and the currency's slash commands.

use super::logic::{self, ShopLine};
use super::store::{self, Buy, EcoSettings, Item};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::{Context, Error, UserError};
use chrono::Utc;
use poise::serenity_prelude::{self as serenity, CreateEmbed, CreateMessage, RoleId};

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn uid(inv: &Invoker<'_>) -> i64 {
    inv.user.id.get() as i64
}

fn name_of(u: &serenity::User) -> String {
    u.global_name.clone().unwrap_or_else(|| u.name.clone())
}

fn money(s: &EcoSettings, n: i64) -> String {
    logic::money(&s.symbol, &s.name, n)
}

/// Quarantined members can't earn, spend or send money.
async fn ensure_free(inv: &Invoker<'_>) -> Result<(), Error> {
    if crate::safety::store::quarantine_get(&inv.data.db, gid(inv), uid(inv)).await.map(|q| q.is_some()).unwrap_or(true) {
        return refuse("You can't do that while you're in quarantine.");
    }
    Ok(())
}

// ---- Members ----

pub async fn balance_core(inv: &Invoker<'_>, who: &serenity::User) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let w = store::wallet(&inv.data.db, gid(inv), who.id.get() as i64).await?;
    Ok(logic::balance_embed(&s.symbol, &s.name, &name_of(who), w.balance, w.earned, w.streak))
}

pub async fn daily_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    ensure_free(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let pay = |streak: i32| logic::daily_pay(s.daily_amount, s.daily_bonus, s.daily_max_streak, streak);
    Ok(match store::claim_daily(&inv.data.db, gid(inv), uid(inv), Utc::now(), pay).await? {
        store::Daily::Claimed { amount, streak, balance } => reply::done(
            Tone::Panel,
            &format!("{} Daily reward", s.symbol),
            &[("You got", money(&s, amount)), ("Streak", format!("{streak} day{}", if streak == 1 { "" } else { "s" })), ("Balance", money(&s, balance))],
            Some("Come back in 20 hours. Miss two days and the streak starts over."),
        ),
        store::Daily::Wait(secs) => return refuse(&format!("You already claimed. Come back in {}.", crate::social::logic::span(secs))),
    })
}

pub async fn pay_core(inv: &Invoker<'_>, to: &serenity::User, amount: i64) -> Result<CreateEmbed, Error> {
    ensure_free(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if !s.pay_enabled {
        return refuse("Sending money to other members is turned off.");
    }
    if to.bot || to.id == inv.user.id {
        return refuse("Pick another member to pay.");
    }
    let amount = logic::validate_amount(amount, logic::MAX_PAY)?;
    if crate::safety::store::quarantine_get(&inv.data.db, gid(inv), to.id.get() as i64).await.map(|q| q.is_some()).unwrap_or(true) {
        return refuse("That member can't receive money right now.");
    }
    let Some(left) = store::transfer(&inv.data.db, gid(inv), uid(inv), to.id.get() as i64, amount).await? else { return refuse("You don't have that much.") };
    Ok(reply::done(Tone::Panel, "Money sent", &[("To", format!("<@{}>", to.id)), ("Amount", money(&s, amount)), ("You have", money(&s, left))], None))
}

pub async fn top_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let top = store::top(&inv.data.db, gid(inv), 10).await?;
    let lines: Vec<String> = top.iter().enumerate().map(|(i, (u, b))| format!("`{}.` <@{u}> · {}", i + 1, money(&s, *b))).collect();
    let intro = lines.is_empty().then_some("Nobody has any yet. Try /coins daily.");
    Ok(reply::list(Tone::Panel, &format!("{} Richest members", s.symbol), intro, &[("Top wallets", lines)]))
}

pub async fn slots_core(inv: &Invoker<'_>, bet: i64) -> Result<CreateEmbed, Error> {
    ensure_free(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let bet = logic::validate_amount(bet, i64::from(s.slots_max_bet))?;
    let reels = logic::spin();
    let paid = logic::slots_payout(reels, bet);
    let Some(balance) = store::play_slots(&inv.data.db, gid(inv), uid(inv), bet, paid).await? else { return refuse("You don't have enough for that bet.") };
    Ok(logic::slots_embed(&s.symbol, &s.name, reels, bet, paid, balance))
}

fn lines_of(items: &[Item]) -> Vec<ShopLine> {
    items.iter().map(|i| ShopLine { id: i.id, name: i.name.clone(), description: i.description.clone(), price: i.price, role_id: i.role_id, stock: i.stock, enabled: i.enabled }).collect()
}

pub async fn shop_view_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    Ok(logic::shop_embed(&s.symbol, &s.name, &lines_of(&store::items(&inv.data.db, gid(inv)).await?)))
}

pub async fn shop_buy_core(inv: &Invoker<'_>, what: &str) -> Result<CreateEmbed, Error> {
    ensure_free(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let Some(item) = store::find_item(&inv.data.db, gid(inv), what).await?.filter(|i| i.enabled) else { return refuse("There's no item with that name. See /shop.") };
    if let Some(r) = item.role_id {
        let m = inv.guild_id.member(inv.ctx, inv.user.id).await?;
        if m.roles.iter().any(|x| x.get() as i64 == r) {
            return refuse("You already have that role.");
        }
        // The role may have changed since it was added to the shop.
        crate::utility::members::commands::check_roles(inv, &[r]).await?;
    }
    let (item, balance) = match store::buy(&inv.data.db, gid(inv), uid(inv), item.id).await? {
        Buy::Bought { item, balance } => (item, balance),
        Buy::NoFunds { price } => return refuse(&format!("That costs {}. You don't have enough.", money(&s, price))),
        Buy::SoldOut => return refuse("That item is sold out."),
        Buy::Gone => return refuse("That item isn't for sale any more."),
    };
    if let Some(r) = item.role_id {
        if inv.ctx.http.add_member_role(inv.guild_id, inv.user.id, RoleId::new(r as u64), Some("Bought in the shop")).await.is_err() {
            store::refund(&inv.data.db, gid(inv), uid(inv), &item).await?;
            return refuse("I couldn't give you that role, so you were not charged.");
        }
    }
    let how = if item.role_id.is_some() { "The role is yours." } else { "It's in your /coins inventory. Use it with /coins use." };
    Ok(reply::done(Tone::Panel, "Bought", &[("Item", item.name.clone()), ("Paid", money(&s, item.price)), ("Balance", money(&s, balance))], Some(how)))
}

pub async fn inventory_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let rows = store::inventory(&inv.data.db, gid(inv), uid(inv)).await?;
    let lines: Vec<String> = rows.iter().map(|(id, n, q)| format!("`#{id}` **{n}** × {q}")).collect();
    let intro = lines.is_empty().then_some("You have no items. Browse /shop.");
    Ok(reply::list(Tone::Panel, "🎒 Inventory", intro, &[("Items", lines)]))
}

/// Uses up one item and tells the staff, who hand over whatever it is.
pub async fn use_core(inv: &Invoker<'_>, what: &str) -> Result<CreateEmbed, Error> {
    ensure_free(inv).await?;
    let Some(item) = store::find_item(&inv.data.db, gid(inv), what).await? else { return refuse("There's no item with that name. See /coins inventory.") };
    if !store::use_item(&inv.data.db, gid(inv), uid(inv), item.id).await? {
        return refuse("You don't have that item.");
    }
    let notice = reply::done(Tone::Panel, "🎒 Item used", &[("Member", format!("<@{}>", inv.user.id)), ("Item", item.name.clone())], Some("Staff: hand this over, then it is done."));
    let channel = crate::staff::store::get_settings(&inv.data.db, gid(inv)).await?.staff_channel;
    let sent = match channel {
        Some(c) => serenity::ChannelId::new(c as u64).send_message(&inv.ctx.http, CreateMessage::new().embed(notice).allowed_mentions(serenity::CreateAllowedMentions::new())).await.is_ok(),
        None => false,
    };
    if !sent {
        // Nobody could be told: the item goes back rather than vanishing.
        sqlx::query("INSERT INTO eco_inventory (guild_id, user_id, item_id, qty) VALUES ($1,$2,$3,1) ON CONFLICT (guild_id, user_id, item_id) DO UPDATE SET qty = eco_inventory.qty + 1").bind(gid(inv)).bind(uid(inv)).bind(item.id).execute(&inv.data.db).await?;
        return refuse("I couldn't tell the staff, so you still have the item. Ask a moderator to set the staff channel.");
    }
    Ok(reply::done(Tone::Panel, "Item used", &[("Item", item.name)], Some("The staff have been told.")))
}

// ---- Staff ----

pub async fn adjust_core(inv: &Invoker<'_>, who: &serenity::User, amount: i64, mode: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if who.bot {
        return refuse("Bots don't have wallets.");
    }
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let (target, a) = (who.id.get() as i64, logic::validate_amount(amount.max(if mode == "set" { 0 } else { amount }), logic::MAX_BALANCE).or_else(|e| if mode == "set" && amount == 0 { Ok(0) } else { Err(e) })?);
    let balance = match mode {
        "give" => store::grant(&inv.data.db, gid(inv), target, a).await?,
        "take" => store::take(&inv.data.db, gid(inv), target, a).await?,
        _ => {
            store::set_balance(&inv.data.db, gid(inv), target, a).await?;
            a
        }
    };
    log_change(inv, &format!("wallet_{mode}"), &format!("<@{target}>"), &format!("{} (now {})", a, balance)).await;
    Ok(reply::done(Tone::Panel, "Wallet changed", &[("Member", format!("<@{target}>")), ("Now has", money(&s, balance))], None))
}

async fn log_change(inv: &Invoker<'_>, key: &str, old: &str, new: &str) {
    let res = async {
        let mut tx = inv.data.db.begin().await?;
        crate::changes::record(&mut tx, gid(inv), &inv.by(), store::AREA, &[(key, old.to_string(), new.to_string())]).await?;
        tx.commit().await
    }
    .await;
    if let Err(e) = res {
        tracing::warn!("economy: logging a change failed: {e}");
    }
}

#[derive(Default, Clone)]
pub struct SetupArgs {
    pub name: Option<String>,
    pub symbol: Option<String>,
    pub daily: Option<i64>,
    pub bonus: Option<i64>,
    pub max_streak: Option<i64>,
    pub slots_max: Option<i64>,
    pub trivia: Option<i64>,
    pub pay: Option<bool>,
}

pub async fn setup_core(inv: &Invoker<'_>, a: SetupArgs) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    if let Some(n) = a.name {
        s.name = logic::validate_name(&n)?;
    }
    if let Some(y) = a.symbol {
        s.symbol = logic::validate_symbol(&y)?;
    }
    if let Some(n) = a.daily {
        s.daily_amount = logic::validate_between("The daily reward", n, 1, 1_000_000)?;
    }
    if let Some(n) = a.bonus {
        s.daily_bonus = logic::validate_between("The streak bonus", n, 0, 100_000)?;
    }
    if let Some(n) = a.max_streak {
        s.daily_max_streak = logic::validate_between("The longest streak that earns a bonus", n, 1, 365)?;
    }
    if let Some(n) = a.slots_max {
        s.slots_max_bet = logic::validate_between("The biggest slots bet", n, 1, 1_000_000)?;
    }
    if let Some(n) = a.trivia {
        s.trivia_per_point = logic::validate_between("Coins per trivia point", n, 0, 10_000)?;
    }
    s.pay_enabled = a.pay.unwrap_or(s.pay_enabled);
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(settings_view(&s))
}

pub fn settings_view(s: &EcoSettings) -> CreateEmbed {
    reply::done(
        Tone::Panel,
        &format!("{} Economy", s.symbol),
        &[
            ("Currency", format!("{} {}", s.symbol, s.name)),
            ("Daily reward", format!("{} + {} per streak day, up to {} days", s.daily_amount, s.daily_bonus, s.daily_max_streak)),
            ("Biggest slots bet", s.slots_max_bet.to_string()),
            ("Trivia winners earn", format!("{} per point", s.trivia_per_point)),
            ("Members can pay each other", if s.pay_enabled { "Yes".into() } else { "No".into() }),
        ],
        None,
    )
}

pub async fn shop_add_core(inv: &Invoker<'_>, name: &str, price: i64, description: Option<&str>, role: Option<i64>, stock: Option<i64>, enabled: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let (name, description, price, stock) = logic::validate_item(name, description.unwrap_or(""), price, stock)?;
    if let Some(r) = role {
        crate::utility::members::commands::check_roles(inv, &[r]).await?;
    }
    let item = Item { id: 0, guild_id: gid(inv), name, description, price, role_id: role, stock, enabled };
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let Some(id) = store::save_item(&inv.data.db, &item, &inv.by()).await? else { return refuse(&format!("The shop holds at most {} items. Remove one first.", logic::MAX_SHOP_ITEMS)) };
    Ok(reply::done(Tone::Panel, "Shop item saved", &[("Item", format!("#{id} {}", item.name)), ("Price", money(&s, item.price))], Some("Adding a name that already exists replaces that item.")))
}

pub async fn shop_remove_core(inv: &Invoker<'_>, what: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(item) = store::find_item(&inv.data.db, gid(inv), what).await? else { return refuse("There's no item with that name. See /shop.") };
    store::remove_item(&inv.data.db, gid(inv), item.id, &inv.by()).await?;
    Ok(reply::done(Tone::Panel, "Shop item removed", &[("Item", item.name)], Some("Members who bought it lose it from their inventory.")))
}

pub async fn check_start_core(inv: &Invoker<'_>, channel: i64, reward: i64, minutes: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let reward = logic::validate_amount(reward, 1_000_000)?;
    let minutes = i64::from(logic::validate_between("An activity check stays open", minutes, 1, 1440)?);
    super::hooks::start_check(inv.ctx, inv.data, inv.guild_id, serenity::ChannelId::new(channel as u64), reward, minutes).await
}

// ---- Slash commands ----

/// Your coins: balance, daily reward, paying, slots and what you own.
#[poise::command(slash_command, guild_only, subcommands("balance", "daily", "pay", "richest", "slots", "inventory", "use_item"))]
pub async fn coins(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// See someone's wallet.
#[poise::command(slash_command, guild_only)]
async fn balance(ctx: Context<'_>, #[description = "Whose wallet (default: yours)"] member: Option<serenity::User>) -> Result<(), Error> {
    let who = member.unwrap_or_else(|| ctx.author().clone());
    reply::send(ctx, balance_core(&Invoker::from_poise(ctx)?, &who).await?).await
}

/// Claim your daily reward.
#[poise::command(slash_command, guild_only)]
async fn daily(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, daily_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Send some of your money to another member.
#[poise::command(slash_command, guild_only)]
async fn pay(ctx: Context<'_>, #[description = "Who gets it"] member: serenity::User, #[description = "How much"] amount: i64) -> Result<(), Error> {
    reply::send(ctx, pay_core(&Invoker::from_poise(ctx)?, &member, amount).await?).await
}

/// The richest members.
#[poise::command(slash_command, guild_only)]
async fn richest(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, top_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Try the slot machine.
#[poise::command(slash_command, guild_only)]
async fn slots(ctx: Context<'_>, #[description = "How much to bet"] bet: i64) -> Result<(), Error> {
    let e = slots_core(&Invoker::from_poise(ctx)?, bet).await?;
    ctx.send(poise::CreateReply::default().embed(e).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
}

/// The shop.
#[poise::command(slash_command, guild_only, subcommands("s_view", "s_buy", "s_add", "s_remove"))]
pub async fn shop(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// See what is for sale.
#[poise::command(slash_command, guild_only, rename = "view")]
async fn s_view(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, shop_view_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Buy something.
#[poise::command(slash_command, guild_only, rename = "buy")]
async fn s_buy(ctx: Context<'_>, #[description = "Item name, or #number"] item: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, shop_buy_core(&Invoker::from_poise(ctx)?, &item).await?).await
}

/// Staff: add or replace a shop item.
#[poise::command(slash_command, guild_only, rename = "add", default_member_permissions = "MANAGE_GUILD")]
async fn s_add(
    ctx: Context<'_>,
    #[description = "Item name"] name: String,
    #[description = "Price"] price: i64,
    #[description = "What it is"] description: Option<String>,
    #[description = "A role the buyer gets"] role: Option<serenity::Role>,
    #[description = "How many can be sold (leave out for no limit)"] stock: Option<i64>,
) -> Result<(), Error> {
    reply::send(ctx, shop_add_core(&Invoker::from_poise(ctx)?, &name, price, description.as_deref(), role.map(|r| r.id.get() as i64), stock, true).await?).await
}

/// Staff: take an item off the shop.
#[poise::command(slash_command, guild_only, rename = "remove", default_member_permissions = "MANAGE_GUILD")]
async fn s_remove(ctx: Context<'_>, #[description = "Item name, or #number"] item: String) -> Result<(), Error> {
    reply::send(ctx, shop_remove_core(&Invoker::from_poise(ctx)?, &item).await?).await
}

/// See what you bought.
#[poise::command(slash_command, guild_only)]
async fn inventory(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, inventory_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Use up an item; the staff are told to hand it over.
#[poise::command(slash_command, guild_only, rename = "use")]
async fn use_item(ctx: Context<'_>, #[description = "Item name, or #number"] item: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, use_core(&Invoker::from_poise(ctx)?, &item).await?).await
}

/// Staff: manage the currency.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD", subcommands("e_give", "e_take", "e_set", "e_setup", "e_view"))]
pub async fn economy(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Give money to a member.
#[poise::command(slash_command, guild_only, rename = "give")]
async fn e_give(ctx: Context<'_>, #[description = "Who"] member: serenity::User, #[description = "How much"] amount: i64) -> Result<(), Error> {
    reply::send(ctx, adjust_core(&Invoker::from_poise(ctx)?, &member, amount, "give").await?).await
}

/// Take money from a member.
#[poise::command(slash_command, guild_only, rename = "take")]
async fn e_take(ctx: Context<'_>, #[description = "Who"] member: serenity::User, #[description = "How much"] amount: i64) -> Result<(), Error> {
    reply::send(ctx, adjust_core(&Invoker::from_poise(ctx)?, &member, amount, "take").await?).await
}

/// Set a member's balance.
#[poise::command(slash_command, guild_only, rename = "set")]
async fn e_set(ctx: Context<'_>, #[description = "Who"] member: serenity::User, #[description = "New balance"] amount: i64) -> Result<(), Error> {
    reply::send(ctx, adjust_core(&Invoker::from_poise(ctx)?, &member, amount, "set").await?).await
}

/// Show the economy settings.
#[poise::command(slash_command, guild_only, rename = "view")]
async fn e_view(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, settings_view(&store::settings(&inv.data.db, gid(&inv)).await?)).await
}

/// Change the currency's name, symbol and rewards.
#[poise::command(slash_command, guild_only, rename = "setup")]
#[allow(clippy::too_many_arguments)]
async fn e_setup(
    ctx: Context<'_>,
    #[description = "Currency name, like coins"] name: Option<String>,
    #[description = "Symbol, an emoji"] symbol: Option<String>,
    #[description = "Daily reward"] daily: Option<i64>,
    #[description = "Extra for each streak day"] bonus: Option<i64>,
    #[description = "Days of streak that add a bonus"] max_streak: Option<i64>,
    #[description = "Biggest slots bet"] slots_max: Option<i64>,
    #[description = "Coins a trivia winner earns per point"] trivia: Option<i64>,
    #[description = "Let members pay each other"] pay: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, setup_core(&Invoker::from_poise(ctx)?, SetupArgs { name, symbol, daily, bonus, max_streak, slots_max, trivia, pay }).await?).await
}

/// Staff: reward members who check in.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD")]
pub async fn activitycheck(
    ctx: Context<'_>,
    #[description = "Channel to post in (default: here)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Reward for checking in"] reward: i64,
    #[description = "Minutes it stays open (default 10)"] minutes: Option<i64>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let ch = channel.map_or(ctx.channel_id().get() as i64, |c| c.id.get() as i64);
    reply::send(ctx, check_start_core(&Invoker::from_poise(ctx)?, ch, reward, minutes.unwrap_or(10)).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_has_both_options_and_subcommands() {
        for c in [coins(), shop(), economy()] {
            assert!(c.parameters.is_empty(), "/{}", c.name);
        }
        let subs = coins().subcommands;
        for c in subs.iter().chain([&activitycheck()]) {
            assert!(c.subcommands.is_empty(), "/{}", c.name);
        }
        assert!(subs.iter().any(|c| c.name == "use"));
    }
}
