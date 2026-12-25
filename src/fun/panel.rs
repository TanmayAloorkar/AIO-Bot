//! The Fun & Social panel (`/fun panel`): games, economy, Art of the Week, social alerts and free games.
//!
//! Ids are `fn:pn:<name>[:<arg>…]`, and every screen is rebuilt from its id, so nothing is kept in memory.
//! A name that opens a pop-up starts with `m-`, and the pop-up reuses the same id.
//! Every name outside [`MEMBER`] needs Manage Server (so a name added later is staff-only until listed).

use super::commands::{self as fc, coinflip, dice, eight_ball};
use super::logic::{self, Category, Difficulty};
use super::store as fs;
use crate::art::{commands as ac, store as ars};
use crate::economy::{commands as ec, logic as el, store as es};
use crate::engage::community::logic::DAYS;
use crate::gamealerts::{commands as gc, logic as gl, store as gs};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::panel::flows::{modal_values, outcome_of};
use crate::reply::{self, Tone};
use crate::social::{commands as sc, logic::Platform, store as ss};
use crate::utility::panel::{picked, single};
use crate::{Context, Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelId, ChannelType, ComponentInteraction, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateMessage, CreateModal, CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption, EditInteractionResponse, InputTextStyle, MessageFlags, ModalInteraction, RoleId,
};
use poise::ChoiceParameter;

const PREFIX: &str = "fn:pn:";

/// What any member may press. Everything else is for staff.
const MEMBER: [&str; 27] = ["home", "games", "trivia", "tcat", "tdif", "tgo", "coin", "ttop", "counting", "ctop", "m-8ball", "m-dice", "eco", "daily", "shop", "buy", "buyok", "inv", "use", "rich", "pay", "paypick", "m-pay", "m-slots", "art", "alerts", "m-clip"];

type Views = (CreateEmbed, Vec<CreateActionRow>);

const P: ButtonStyle = ButtonStyle::Primary;
const S: ButtonStyle = ButtonStyle::Secondary;
const G: ButtonStyle = ButtonStyle::Success;
const D: ButtonStyle = ButtonStyle::Danger;

// ---- Building blocks ----

fn btn(id: &str, label: &str, style: ButtonStyle) -> CreateButton {
    CreateButton::new(format!("{PREFIX}{id}")).label(label).style(style)
}

fn back(to: &str) -> CreateButton {
    btn(to, "← Back", S)
}

fn row(buttons: Vec<CreateButton>) -> CreateActionRow {
    CreateActionRow::Buttons(buttons)
}

fn menu(id: &str, placeholder: &str, kind: CreateSelectMenuKind) -> CreateSelectMenu {
    CreateSelectMenu::new(format!("{PREFIX}{id}"), kind).placeholder(placeholder.chars().take(150).collect::<String>())
}

fn channel_menu(id: &str, placeholder: &str) -> CreateActionRow {
    picked_channel_menu(id, placeholder, None)
}

fn picked_channel_menu(id: &str, placeholder: &str, chosen: Option<i64>) -> CreateActionRow {
    let default_channels = chosen.map(|c| vec![ChannelId::new(c as u64)]);
    CreateActionRow::SelectMenu(menu(id, placeholder, CreateSelectMenuKind::Channel { channel_types: Some(vec![ChannelType::Text, ChannelType::News]), default_channels }))
}

/// A role menu that can also be emptied.
fn role_menu(id: &str, placeholder: &str, current: Option<i64>) -> CreateActionRow {
    let default = current.map(|r| vec![RoleId::new(r as u64)]);
    CreateActionRow::SelectMenu(menu(id, placeholder, CreateSelectMenuKind::Role { default_roles: default }).min_values(0))
}

fn user_menu(id: &str, placeholder: &str) -> CreateActionRow {
    CreateActionRow::SelectMenu(menu(id, placeholder, CreateSelectMenuKind::User { default_users: None }))
}

/// (value, label, chosen). `None` when there is nothing to choose.
fn list_menu(id: &str, placeholder: &str, opts: Vec<(String, String, bool)>) -> Option<CreateSelectMenu> {
    if opts.is_empty() {
        return None;
    }
    let o = opts.into_iter().take(25).map(|(v, l, on)| CreateSelectMenuOption::new(l.chars().take(100).collect::<String>(), v).default_selection(on)).collect();
    Some(menu(id, placeholder, CreateSelectMenuKind::String { options: o }))
}

fn select(id: &str, placeholder: &str, opts: Vec<(String, String, bool)>) -> Option<CreateActionRow> {
    list_menu(id, placeholder, opts).map(CreateActionRow::SelectMenu)
}

fn page(title: &str, text: &str) -> CreateEmbed {
    CreateEmbed::new().colour(Tone::Panel.colour()).title(title).description(text)
}

fn switch(on: bool, what: &str) -> String {
    format!("{what}: {}", if on { "turn off" } else { "turn on" })
}

// ---- Screens that need no data ----

pub fn home() -> Views {
    let e = page("🎈 Fun & Social", "Games, coins, art and alerts. Press a button; only you see the reply. Staff settings are checked when pressed.")
        .field("Games", "Trivia, counting, magic 8 ball, dice, coin flip", false)
        .field("Economy", "Balance, daily reward, shop, slots, pay a friend", false)
        .field("Art of the Week", "Past winners and how to enter", false)
        .field("Alerts", "Creator posts, free games and Twitch clips", false);
    (e, vec![row(vec![btn("games", "Games", P), btn("eco", "Economy", P), btn("art", "Art of the Week", P), btn("alerts", "Alerts", S)])])
}

fn games() -> Views {
    let e = page("🎲 Games", "Pick a game. The cute commands stay as `/cute`, because they need you to pick a person.");
    (
        e,
        vec![
            row(vec![btn("trivia", "Trivia", P), btn("m-8ball", "Magic 8 ball", S), btn("coin", "Flip a coin", S), btn("m-dice", "Roll dice", S)]),
            row(vec![btn("ttop", "Trivia leaderboard", S), btn("counting", "Counting", S), btn("gset", "Game settings", S), back("home")]),
        ],
    )
}

fn choices<T: ChoiceParameter + Copy>(chosen: usize) -> Vec<(String, String, bool)> {
    (0..T::list().len()).filter_map(|i| T::from_index(i).map(|t| (i.to_string(), t.name().to_string(), i == chosen))).collect()
}

fn trivia(cat: usize, diff: usize) -> Views {
    let e = page("🧠 Trivia", "Choose a topic and how hard, then start. The question is posted in this channel for everyone.");
    let mut rows = vec![];
    rows.extend(select(&format!("tcat:{diff}"), "Topic", choices::<Category>(cat)));
    rows.extend(select(&format!("tdif:{cat}"), "Difficulty", choices::<Difficulty>(diff)));
    rows.push(row(vec![btn(&format!("tgo:{cat}:{diff}"), "Start the question", G), back("games")]));
    (e, rows)
}

fn alerts_home() -> Views {
    let e = page("🔔 Alerts", "Posts from creators, and free games. Anyone can submit a Twitch clip when clips are open.");
    (e, vec![row(vec![btn("feeds", "Creator feeds", P), btn("deals", "Free games", P), btn("m-clip", "Submit a clip", S), back("home")])])
}

/// The first step of adding a feed: a pop-up can't hold menus, so platform and channel are picked first.
fn add_feed(platform: Option<Platform>, channel: Option<i64>) -> Views {
    let e = page("Add a feed", "Pick the platform and where to post, then press Next.");
    let ch = channel.map_or("-".into(), |c| c.to_string());
    let key = platform.map_or("-", Platform::key);
    let mut rows = vec![];
    rows.extend(select(&format!("ap:{ch}"), "Platform", Platform::ALL.iter().map(|p| (p.key().to_string(), p.label().to_string(), Some(*p) == platform)).collect()));
    rows.push(picked_channel_menu(&format!("ac:{key}"), "Post in…", channel));
    let mut last = vec![];
    if let (Some(p), Some(c)) = (platform, channel) {
        last.push(btn(&format!("m-feed:{}:{c}", p.key()), "Next", G));
    }
    last.push(back("feeds"));
    rows.push(row(last));
    (e, rows)
}

// ---- Screens built from data ----

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn channel_name(inv: &Invoker<'_>, id: Option<i64>, none: &str) -> String {
    let Some(id) = id else { return none.to_string() };
    inv.ctx.cache.guild(inv.guild_id).and_then(|g| g.channels.get(&ChannelId::new(id as u64)).map(|c| format!("#{}", c.name))).unwrap_or_else(|| "a deleted channel".into())
}

fn live_role(inv: &Invoker<'_>, id: Option<i64>) -> Option<i64> {
    id.filter(|r| inv.ctx.cache.guild(inv.guild_id).is_some_and(|g| g.roles.contains_key(&RoleId::new(*r as u64))))
}

async fn game_settings(inv: &Invoker<'_>) -> Result<Views, Error> {
    let s = fs::settings(&inv.data.db, gid(inv)).await?;
    let ch = |c: Option<i64>, none: &str| c.map_or(none.to_string(), |c| format!("<#{c}>"));
    let e = page(
        "Game settings",
        &format!("**Counting** {} in {}, milestone every {}\n**Trivia** {} seconds, {}", if s.counting_enabled { "On" } else { "Off" }, ch(s.counting_channel, "no channel"), s.counting_every, s.trivia_secs, ch(s.trivia_channel, "any channel")),
    );
    let mut buttons = vec![btn("ctog", &switch(s.counting_enabled, "Counting"), if s.counting_enabled { D } else { G }), btn("m-timing", "Numbers & timing", S), btn("creset", "Restart the count", D)];
    if s.trivia_channel.is_some() {
        buttons.push(btn("tany", "Trivia anywhere", S));
    }
    buttons.push(back("games"));
    let rows = vec![channel_menu("cch", &format!("Counting channel: {}", channel_name(inv, s.counting_channel, "not set"))), channel_menu("tch", &format!("Only run trivia in: {}", channel_name(inv, s.trivia_channel, "any channel"))), row(buttons)];
    Ok((e, rows))
}

fn eco_rows() -> Vec<CreateActionRow> {
    vec![
        row(vec![btn("daily", "Daily reward", G), btn("shop", "Shop", P), btn("m-slots", "Slots", P), btn("pay", "Pay someone", S)]),
        row(vec![btn("inv", "Inventory", S), btn("rich", "Richest", S), btn("estaff", "Staff", S), back("home")]),
    ]
}

/// (value, label) for the items a menu offers; `for_sale` keeps only what can be bought now.
async fn item_options(inv: &Invoker<'_>, for_sale: bool) -> Result<Vec<(String, String, bool)>, Error> {
    let s = es::settings(&inv.data.db, gid(inv)).await?;
    let items = es::items(&inv.data.db, gid(inv)).await?;
    Ok(items.iter().filter(|i| !for_sale || (i.enabled && i.stock != Some(0))).map(|i| (i.id.to_string(), format!("{} · {}", i.name, el::money(&s.symbol, &s.name, i.price)), false)).collect())
}

async fn shop(inv: &Invoker<'_>) -> Result<Views, Error> {
    let mut rows = vec![];
    rows.extend(select("buy", "Buy something…", item_options(inv, true).await?));
    rows.push(row(vec![back("eco")]));
    Ok((ec::shop_view_core(inv).await?, rows))
}

async fn confirm_buy(inv: &Invoker<'_>, item: i64) -> Result<Views, Error> {
    let s = es::settings(&inv.data.db, gid(inv)).await?;
    let Some(i) = es::find_item(&inv.data.db, gid(inv), &format!("#{item}")).await?.filter(|i| i.enabled) else { return Err(UserError("That item isn't for sale any more.".into()).into()) };
    let have = es::wallet(&inv.data.db, gid(inv), inv.user.id.get() as i64).await?.balance;
    let e = page(&format!("Buy {}?", i.name), &format!("Costs **{}**. You have {}.", el::money(&s.symbol, &s.name, i.price), el::money(&s.symbol, &s.name, have)));
    Ok((e, vec![row(vec![btn(&format!("buyok:{item}"), "Buy it", G), btn("shop", "Cancel", S)])]))
}

async fn inventory(inv: &Invoker<'_>) -> Result<Views, Error> {
    let have = es::inventory(&inv.data.db, gid(inv), inv.user.id.get() as i64).await?;
    let mut rows = vec![];
    rows.extend(select("use", "Use an item…", have.iter().map(|(id, n, q)| (id.to_string(), format!("{n} × {q}"), false)).collect()));
    rows.push(row(vec![back("eco")]));
    Ok((ec::inventory_core(inv).await?, rows))
}

async fn eco_staff(inv: &Invoker<'_>) -> Result<Views, Error> {
    let s = es::settings(&inv.data.db, gid(inv)).await?;
    let rows = vec![
        row(vec![btn("m-currency", "Currency & rewards", S), btn("m-item", "Add shop item", G), btn("check", "Activity check", P)]),
        row(vec![btn("rmitem", "Remove shop item", S), btn("wallet", "Change a wallet", S), btn("paytog", if s.pay_enabled { "Stop paying" } else { "Allow paying" }, if s.pay_enabled { D } else { G }), back("eco")]),
    ];
    Ok((ec::settings_view(&s), rows))
}

async fn remove_item(inv: &Invoker<'_>) -> Result<Views, Error> {
    let opts = item_options(inv, false).await?;
    let e = page("Remove a shop item", if opts.is_empty() { "The shop is empty." } else { "Members who bought it lose it from their inventory." });
    let mut rows = vec![];
    rows.extend(select("rmpick", "Item to remove…", opts));
    rows.push(row(vec![back("estaff")]));
    Ok((e, rows))
}

async fn art(inv: &Invoker<'_>) -> Result<Views, Error> {
    Ok((ac::view_core(inv).await?, vec![row(vec![btn("astaff", "Staff", S), back("home")])]))
}

async fn art_staff(inv: &Invoker<'_>) -> Result<Views, Error> {
    let s = ars::settings(&inv.data.db, gid(inv)).await?;
    let e = page("Art settings", &format!("**State** {}\n**Day** {} **Hour** {}:00 **Emoji** {}", if s.enabled { "On" } else { "Off" }, DAYS[s.day.clamp(0, 6) as usize], s.hour, s.emoji));
    let rows = vec![
        channel_menu("aart", &format!("Art channel: {}", channel_name(inv, s.art_channel, "not set"))),
        channel_menu("ashow", &format!("Showcase channel: {}", channel_name(inv, s.showcase_channel, "not set"))),
        row(vec![btn("atog", if s.enabled { "Turn off" } else { "Turn on" }, if s.enabled { D } else { G }), btn("m-art", "Day, time & emoji", S), btn("apick", "Post the winner now", P), back("art")]),
    ];
    Ok((e, rows))
}

async fn feeds(inv: &Invoker<'_>) -> Result<Views, Error> {
    let list = ss::feeds(&inv.data.db, gid(inv)).await?;
    let opts = list.iter().map(|f| (f.id.to_string(), format!("#{} {} · {}", f.id, Platform::parse(&f.platform).map_or(f.platform.as_str(), |p| p.key()), if f.label.is_empty() { &f.account } else { &f.label }), false)).collect();
    let mut rows = vec![];
    rows.extend(select("feedpick", "Manage a feed…", opts));
    rows.push(row(vec![btn("addfeed", "Add a feed", G), btn("aset", "Settings", S), back("alerts")]));
    Ok((sc::list_core(inv).await?, rows))
}

async fn one_feed(inv: &Invoker<'_>, id: i64) -> Result<Views, Error> {
    let Some(f) = ss::get_feed(&inv.data.db, gid(inv), id).await? else { return Err(UserError("That feed is gone. Open the list again.".into()).into()) };
    let or = |s: &str, none: &str| if s.is_empty() { none.to_string() } else { s.to_string() };
    let platform = Platform::parse(&f.platform).map_or_else(|| f.platform.clone(), |p| p.label().to_string());
    let name: String = or(&f.label, &f.account).chars().take(100).collect();
    let e = page(&format!("Feed #{} · {name}", f.id), &sc::feed_line(&f))
        .field("Platform", platform, true)
        .field("Kinds", or(&f.kinds, "all"), true)
        .field("Only words", or(&f.include_words, "any"), true)
        .field("Skips", or(&f.exclude_words, "none"), true)
        .field("Wording", or(&f.template, "the platform's").chars().take(200).collect::<String>(), true)
        .field("Last problem", or(&f.last_error, "none").chars().take(200).collect::<String>(), true);
    let rows = vec![
        channel_menu(&format!("fch:{id}"), &format!("Post in: {}", channel_name(inv, Some(f.channel_id), "not set"))),
        role_menu(&format!("frole:{id}"), "Ping role: nobody", live_role(inv, f.role_id)),
        row(vec![btn(&format!("m-filters:{id}"), "Filters & name", S), btn(&format!("m-template:{id}"), "Message wording", S), btn(&format!("fcheck:{id}"), "Check now", S), btn(&format!("ftog:{id}"), if f.enabled { "Pause" } else { "Resume" }, S)]),
        row(vec![btn(&format!("frem:{id}"), "Remove", D), back("feeds")]),
    ];
    Ok((e, rows))
}

async fn alert_settings(inv: &Invoker<'_>) -> Result<Views, Error> {
    let s = ss::settings(&inv.data.db, gid(inv)).await?;
    let on = |b: bool| if b { G } else { S };
    let rows = vec![
        channel_menu("aclips", &format!("Clips channel: {}", channel_name(inv, s.clips_channel, "not set"))),
        row(vec![btn("abundle", &switch(s.bundle, "Bundling"), on(s.bundle)), btn("aclipson", &switch(s.clips_enabled, "Clips"), on(s.clips_enabled)), btn("arecap", &switch(s.recaps, "Recaps"), on(s.recaps)), back("feeds")]),
    ];
    Ok((sc::view_settings(&s), rows))
}

async fn deals(inv: &Invoker<'_>) -> Result<Views, Error> {
    let s = gs::settings(&inv.data.db, gid(inv)).await?;
    let watched = gl::kinds_of(&s.kinds);
    let labels = [("game", "Free games"), ("loot", "In-game loot"), ("beta", "Betas and early access")];
    let kinds = labels.iter().map(|(k, l)| (k.to_string(), l.to_string(), watched.contains(k))).collect();
    let mut rows = vec![channel_menu("dch", &format!("Post in: {}", channel_name(inv, s.channel, "not set"))), role_menu("drole", "Ping role: nobody", live_role(inv, s.ping_role))];
    rows.extend(list_menu("dkinds", "What to watch…", kinds).map(|m| CreateActionRow::SelectMenu(m.min_values(1).max_values(3))));
    rows.push(row(vec![btn("dtog", if s.enabled { "Turn off" } else { "Turn on" }, if s.enabled { D } else { G }), btn("m-plat", "Platforms", S), btn("dcheck", "Check now", S), back("alerts")]));
    Ok((gc::view(&s), rows))
}

// ---- Pop-ups ----

fn input(id: &str, label: &str, value: &str, max: u16, required: bool) -> CreateInputText {
    let t = CreateInputText::new(if max > 100 { InputTextStyle::Paragraph } else { InputTextStyle::Short }, label, id).max_length(max).required(required);
    // Discord refuses an empty prefilled value.
    if value.is_empty() { t } else { t.value(value) }
}

fn modal(id: &str, title: &str, inputs: Vec<CreateInputText>) -> CreateModal {
    CreateModal::new(format!("{PREFIX}{id}"), title).components(inputs.into_iter().map(CreateActionRow::InputText).collect())
}

/// The pop-up for `id`, filled with what is set now.
async fn pop_up(inv: &Invoker<'_>, id: &str) -> Result<CreateModal, Error> {
    let mut parts = id.split(':');
    let name = parts.next().unwrap_or_default();
    let args: Vec<&str> = parts.collect();
    let feed = || async {
        let n: i64 = args.first().and_then(|a| a.parse().ok()).unwrap_or_default();
        ss::get_feed(&inv.data.db, gid(inv), n).await?.ok_or_else(|| Error::from(UserError("That feed is gone. Open the list again.".into())))
    };
    Ok(match name {
        "m-8ball" => modal(id, "Ask the magic 8 ball", vec![input("q", "Your question", "", 100, true)]),
        "m-dice" => modal(id, "Roll dice", vec![input("r", "What to roll, like d20 or 2d6+1", "d6", 20, true)]),
        "m-slots" => {
            let max = es::settings(&inv.data.db, gid(inv)).await?.slots_max_bet;
            modal(id, "Slots", vec![input("b", &format!("Your bet (1 to {max})"), "", 12, true)])
        }
        "m-pay" => modal(id, "Pay someone", vec![input("a", "How much", "", 12, true)]),
        "m-clip" => modal(id, "Submit a clip", vec![input("l", "Twitch clip link", "", 200, true).style(InputTextStyle::Short), input("n", "A few words (optional)", "", 200, false)]),
        "m-timing" => {
            let s = fs::settings(&inv.data.db, gid(inv)).await?;
            modal(
                id,
                "Numbers & timing",
                vec![
                    input("e", "Milestone every (10 to 100000)", &s.counting_every.to_string(), 7, true),
                    input("s", "Seconds to answer trivia (10 to 60)", &s.trivia_secs.to_string(), 3, true),
                    input("t", "Same member twice? (yes or no)", if s.counting_double { "yes" } else { "no" }, 3, true),
                ],
            )
        }
        "m-currency" => {
            let s = es::settings(&inv.data.db, gid(inv)).await?;
            modal(
                id,
                "Currency & rewards",
                vec![
                    input("n", "Name, a space, then the symbol", &format!("{} {}", s.name, s.symbol), 70, true),
                    input("d", "Daily reward, streak bonus, streak days", &format!("{}, {}, {}", s.daily_amount, s.daily_bonus, s.daily_max_streak), 40, true),
                    input("b", "Biggest slots bet", &s.slots_max_bet.to_string(), 8, true),
                    input("t", "Trivia coins per point (0 for none)", &s.trivia_per_point.to_string(), 6, true),
                ],
            )
        }
        "m-item" => modal(
            id,
            "Add a shop item",
            vec![input("n", "Name", "", 40, true), input("p", "Price", "", 12, true), input("d", "Description (optional)", "", 200, false), input("r", "Role the buyer gets (name, optional)", "", 100, false), input("s", "Stock (empty for no limit)", "", 7, false)],
        ),
        "m-wallet" => modal(id, "Change a wallet", vec![input("a", "Amount", "", 13, true)]),
        "m-check" => modal(id, "Activity check", vec![input("r", "Reward for checking in", "25", 8, true), input("m", "Minutes it stays open (1 to 1440)", "10", 4, true)]),
        "m-art" => {
            let s = ars::settings(&inv.data.db, gid(inv)).await?;
            modal(
                id,
                "Day, time & emoji",
                vec![input("d", "Day (Monday to Sunday)", DAYS[s.day.clamp(0, 6) as usize], 9, true), input("h", "Hour (0 to 23)", &s.hour.to_string(), 2, true), input("e", "Voting emoji", &s.emoji, 64, true)],
            )
        }
        "m-plat" => {
            let s = gs::settings(&inv.data.db, gid(inv)).await?;
            modal(id, "Platforms", vec![input("p", "Names with commas (empty means all)", &s.platforms, 200, false)])
        }
        "m-feed" => modal(id, "Add a feed", vec![input("a", "Name, handle or link", "", 200, true).style(InputTextStyle::Short), input("l", "Name to show (optional)", "", 60, false)]),
        "m-filters" => {
            let f = feed().await?;
            modal(
                id,
                "Filters & name",
                vec![
                    input("l", "Name to show", &f.label, 60, false),
                    input("k", "Only these kinds (empty means all)", &f.kinds, 100, false),
                    input("i", "Only posts with these words", &f.include_words, 1000, false),
                    input("x", "Skip posts with these words", &f.exclude_words, 1000, false),
                ],
            )
        }
        "m-template" => {
            let f = feed().await?;
            modal(id, "Message wording", vec![input("t", "Use {title} {link} {author} {summary}", &f.template, 1000, false)])
        }
        _ => return Err(UserError("This button is out of date. Open the panel again.".into()).into()),
    })
}

// ---- Reading what was typed ----

fn number(t: &str) -> Result<i64, Error> {
    t.trim().replace(',', "").parse::<i64>().map_err(|_| UserError("Give whole numbers, like 50.".into()).into())
}

fn yes_no(t: &str) -> Result<bool, Error> {
    match t.trim().to_ascii_lowercase().as_str() {
        "yes" | "y" => Ok(true),
        "no" | "n" => Ok(false),
        _ => Err(UserError("Answer yes or no.".into()).into()),
    }
}

fn weekday(t: &str) -> Result<i64, Error> {
    let t = t.trim().to_ascii_lowercase();
    DAYS.iter().position(|d| t.len() >= 3 && d.to_ascii_lowercase().starts_with(&t)).map(|i| i as i64).ok_or_else(|| UserError("Give a day, like Sunday.".into()).into())
}

/// "coins 🪙": everything before the last space is the name.
fn name_and_symbol(t: &str) -> Result<(String, String), Error> {
    let t = t.trim();
    let (n, s) = t.rsplit_once(char::is_whitespace).ok_or_else(|| UserError("Write the name, a space, then the symbol, like coins 🪙.".into()))?;
    Ok((n.trim().to_string(), s.to_string()))
}

fn three(t: &str) -> Result<[i64; 3], Error> {
    let n: Vec<i64> = t.split(',').map(number).collect::<Result<_, _>>()?;
    n.try_into().map_err(|_| UserError("Give three numbers with commas, like 100, 10, 7.".into()).into())
}

fn role_by_name(inv: &Invoker<'_>, name: &str) -> Result<Option<i64>, Error> {
    let name = name.trim().trim_start_matches('@');
    if name.is_empty() {
        return Ok(None);
    }
    let g = inv.ctx.cache.guild(inv.guild_id).ok_or("guild not in cache")?;
    let found = g.roles.values().find(|r| r.name.eq_ignore_ascii_case(name)).map(|r| r.id.get() as i64);
    found.map(Some).ok_or_else(|| UserError("There is no role with that name.".into()).into())
}

// ---- Handling ----

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let res = match interaction {
        serenity::Interaction::Component(ci) if ci.data.custom_id.starts_with(PREFIX) && ci.guild_id == Some(data.home_guild) => on_component(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if mi.data.custom_id.starts_with(PREFIX) && mi.guild_id == Some(data.home_guild) => on_modal(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("fun panel interaction failed: {e:?}");
    }
}

fn failed(e: Error) -> CreateEmbed {
    outcome_of("fun panel", false, Err(e))
}

fn name_of_id(id: &str) -> &str {
    id.split(':').next().unwrap_or_default()
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<(), Error> {
    let path = ci.data.custom_id.strip_prefix(PREFIX).unwrap_or_default().to_string();
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    let name = name_of_id(&path);
    if !MEMBER.contains(&name) {
        if let Err(e) = require_manage_server(&inv).await {
            ci.create_response(&ctx.http, single(failed(e))).await?;
            return Ok(());
        }
    }
    let picks = picked(ci);
    let first = picks.first().cloned().unwrap_or_default();
    // Pop-ups answer at once; two menus lead straight to one.
    let pop = match name {
        "paypick" => Some(format!("m-pay:{first}")),
        "chpick" => Some(format!("m-check:{first}")),
        n if n.starts_with("m-") => Some(path.clone()),
        _ => None,
    };
    if let Some(id) = pop {
        let r = match pop_up(&inv, &id).await {
            Ok(m) => CreateInteractionResponse::Modal(m),
            Err(e) => single(failed(e)),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    let eph = ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL));
    if eph {
        ci.create_response(&ctx.http, CreateInteractionResponse::Acknowledge).await?;
    } else {
        ci.defer_ephemeral(&ctx.http).await?;
    }
    let quiet = CreateAllowedMentions::new;
    match act(&inv, ci.channel_id, &path, &picks).await {
        Ok((e, rows)) => {
            ci.edit_response(&ctx.http, EditInteractionResponse::new().embed(e).components(rows).allowed_mentions(quiet())).await?;
        }
        // A refusal leaves the screen that was open.
        Err(e) if eph => {
            ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(failed(e)).ephemeral(true)).await?;
        }
        Err(e) => {
            ci.edit_response(&ctx.http, EditInteractionResponse::new().embed(failed(e)).allowed_mentions(quiet())).await?;
        }
    }
    Ok(())
}

/// What pressing `path` does, and the screen it leaves open.
async fn act(inv: &Invoker<'_>, here: ChannelId, path: &str, picks: &[String]) -> Result<Views, Error> {
    let mut parts = path.split(':');
    let name = parts.next().unwrap_or_default();
    let args: Vec<&str> = parts.collect();
    let arg = |i: usize| args.get(i).copied().unwrap_or("-");
    let first = picks.first().map(String::as_str).unwrap_or_default();
    let pick_num = || first.parse::<i64>().map_err(|_| Error::from(UserError("Pick something from the menu.".into())));
    let arg_num = |i: usize| number(arg(i));
    let idx = |t: &str| t.parse::<usize>().unwrap_or(0);
    let done = |e: CreateEmbed, to: &str| (e, vec![row(vec![back(to)])]);
    let me = inv.user.clone();
    Ok(match name {
        "home" => home(),
        "games" => games(),
        "trivia" => trivia(0, 0),
        "tcat" => trivia(idx(first), idx(arg(0))),
        "tdif" => trivia(idx(arg(0)), idx(first)),
        "tgo" => {
            let cat = Category::from_index(idx(arg(0))).unwrap_or(Category::Any);
            let diff = Difficulty::from_index(idx(arg(1))).unwrap_or(Difficulty::Any);
            done(fc::trivia_start_core(inv, here, cat, diff).await?, "games")
        }
        "coin" => (CreateEmbed::new().colour(reply::BAR).title(format!("🪙 {}", logic::coinflip())), vec![row(vec![btn("coin", "Flip again", S), back("games")])]),
        "ttop" => done(fc::trivia_top_core(inv).await?, "games"),
        "counting" => (fc::counting_status_core(inv).await?, vec![row(vec![btn("ctop", "Leaderboard", S), back("games")])]),
        "ctop" => done(fc::counting_top_core(inv).await?, "counting"),

        "gset" => game_settings(inv).await?,
        "cch" => {
            drop(fc::counting_setup_core(inv, None, Some(pick_num()?), None, None).await?);
            game_settings(inv).await?
        }
        "tch" => {
            drop(fc::trivia_setup_core(inv, None, Some(pick_num()?), false).await?);
            game_settings(inv).await?
        }
        "tany" => {
            drop(fc::trivia_setup_core(inv, None, None, true).await?);
            game_settings(inv).await?
        }
        "ctog" => {
            let on = fs::settings(&inv.data.db, gid(inv)).await?.counting_enabled;
            drop(fc::counting_setup_core(inv, Some(!on), None, None, None).await?);
            game_settings(inv).await?
        }
        "creset" => done(fc::counting_reset_core(inv).await?, "gset"),

        "eco" => (ec::balance_core(inv, &me).await?, eco_rows()),
        "daily" => done(ec::daily_core(inv).await?, "eco"),
        "shop" => shop(inv).await?,
        "buy" => confirm_buy(inv, pick_num()?).await?,
        "buyok" => (ec::shop_buy_core(inv, &format!("#{}", arg_num(0)?)).await?, vec![row(vec![btn("inv", "Inventory", S), back("shop")])]),
        "inv" => inventory(inv).await?,
        "use" => done(ec::use_core(inv, &format!("#{}", pick_num()?)).await?, "inv"),
        "rich" => done(ec::top_core(inv).await?, "eco"),
        "pay" => (page("Pay a member", "Who gets it? You type the amount next."), vec![user_menu("paypick", "Choose a member"), row(vec![back("eco")])]),

        "estaff" => eco_staff(inv).await?,
        "paytog" => {
            let on = es::settings(&inv.data.db, gid(inv)).await?.pay_enabled;
            drop(ec::setup_core(inv, ec::SetupArgs { pay: Some(!on), ..Default::default() }).await?);
            eco_staff(inv).await?
        }
        "rmitem" => remove_item(inv).await?,
        "rmpick" => {
            drop(ec::shop_remove_core(inv, &format!("#{}", pick_num()?)).await?);
            remove_item(inv).await?
        }
        "wallet" => (page("Change a wallet", "Pick a member, then give, take or set."), vec![user_menu("wpick", "Choose a member"), row(vec![back("estaff")])]),
        "wpick" => {
            let u = pick_num()?;
            let w = es::wallet(&inv.data.db, gid(inv), u).await?;
            let s = es::settings(&inv.data.db, gid(inv)).await?;
            let e = page("Change a wallet", &format!("<@{u}> has {}.", el::money(&s.symbol, &s.name, w.balance)));
            (e, vec![row(vec![btn(&format!("m-wallet:give:{u}"), "Give", G), btn(&format!("m-wallet:take:{u}"), "Take", D), btn(&format!("m-wallet:set:{u}"), "Set to", S), back("estaff")])])
        }
        "check" => (page("✅ Activity check", "Pick the channel. You set the reward and time next."), vec![channel_menu("chpick", "Channel to post in"), row(vec![back("estaff")])]),

        "art" => art(inv).await?,
        "astaff" => art_staff(inv).await?,
        "aart" => {
            drop(ac::setup_core(inv, ac::SetupArgs { art_channel: Some(pick_num()?), ..Default::default() }).await?);
            art_staff(inv).await?
        }
        "ashow" => {
            drop(ac::setup_core(inv, ac::SetupArgs { showcase_channel: Some(pick_num()?), ..Default::default() }).await?);
            art_staff(inv).await?
        }
        "atog" => {
            let on = ars::settings(&inv.data.db, gid(inv)).await?.enabled;
            drop(ac::setup_core(inv, ac::SetupArgs { enabled: Some(!on), ..Default::default() }).await?);
            art_staff(inv).await?
        }
        "apick" => done(ac::pick_core(inv, None).await?, "astaff"),

        "alerts" => alerts_home(),
        "feeds" => feeds(inv).await?,
        "feedpick" => one_feed(inv, pick_num()?).await?,
        "addfeed" => add_feed(None, None),
        "ap" => add_feed(Platform::parse(first), arg(0).parse().ok()),
        "ac" => add_feed(Platform::parse(arg(0)), Some(pick_num()?)),
        "fch" | "frole" | "ftog" => {
            let id = arg_num(0)?;
            let mut a = sc::EditArgs::default();
            match name {
                "fch" => a.channel = Some(pick_num()?),
                "frole" => {
                    a.role = first.parse().ok();
                    a.clear_role = a.role.is_none();
                }
                _ => a.enabled = ss::get_feed(&inv.data.db, gid(inv), id).await?.map(|f| !f.enabled),
            }
            drop(sc::edit_core(inv, id, a).await?);
            one_feed(inv, id).await?
        }
        "fcheck" => {
            let id = arg_num(0)?;
            (sc::check_core(inv, id).await?, vec![row(vec![back(&format!("feed:{id}"))])])
        }
        "feed" => one_feed(inv, arg_num(0)?).await?,
        "frem" => {
            drop(sc::remove_core(inv, arg_num(0)?).await?);
            feeds(inv).await?
        }
        "aset" => alert_settings(inv).await?,
        "aclips" => {
            drop(sc::setup_core(inv, None, None, Some(true), Some(pick_num()?)).await?);
            alert_settings(inv).await?
        }
        "abundle" | "aclipson" | "arecap" => {
            let s = ss::settings(&inv.data.db, gid(inv)).await?;
            let flip = |is: bool, on: &str| (name == on).then_some(!is);
            drop(sc::setup_core(inv, flip(s.bundle, "abundle"), flip(s.recaps, "arecap"), flip(s.clips_enabled, "aclipson"), None).await?);
            alert_settings(inv).await?
        }
        "deals" => deals(inv).await?,
        "dch" | "drole" | "dkinds" | "dtog" => {
            let s = gs::settings(&inv.data.db, gid(inv)).await?;
            let mut a = gc::SetupArgs { enabled: None, channel: None, ping_role: None, clear_ping: false, platforms: None, kinds: None };
            match name {
                "dch" => a.channel = Some(pick_num()?),
                "drole" => {
                    a.ping_role = first.parse().ok();
                    a.clear_ping = a.ping_role.is_none();
                }
                "dkinds" => a.kinds = Some(picks.join(", ")),
                _ => a.enabled = Some(!s.enabled),
            }
            drop(gc::setup_core(inv, a).await?);
            deals(inv).await?
        }
        "dcheck" => done(gc::check_core(inv).await?, "deals"),
        _ => return Err(UserError("This button is out of date. Open the panel again.".into()).into()),
    })
}

async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Result<(), Error> {
    let path = mi.data.custom_id.strip_prefix(PREFIX).unwrap_or_default().to_string();
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let res = submit(&inv, &path, &modal_values(mi)).await;
    let e = match res {
        Ok(e) => e,
        Err(e) => failed(e),
    };
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(e).ephemeral(true).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}

async fn submit(inv: &Invoker<'_>, path: &str, v: &[String]) -> Result<CreateEmbed, Error> {
    let mut parts = path.split(':');
    let name = parts.next().unwrap_or_default();
    let args: Vec<&str> = parts.collect();
    let arg = |i: usize| args.get(i).copied().unwrap_or_default();
    let get = |i: usize| v.get(i).map(String::as_str).unwrap_or_default();
    if !MEMBER.contains(&name) {
        require_manage_server(inv).await?;
    }
    let user = |id: &str| {
        let id = id.parse::<u64>().ok().filter(|n| *n > 0);
        async move {
            match id {
                Some(n) => Ok::<_, Error>(inv.ctx.http.get_user(serenity::UserId::new(n)).await?),
                None => Err(UserError("Pick a member.".into()).into()),
            }
        }
    };
    match name {
        "m-8ball" => Ok(logic::eight_ball(get(0))?),
        "m-dice" => {
            let d = logic::parse_dice(get(0))?;
            let (rolls, total) = logic::roll(&d);
            Ok(logic::dice_embed(&d, &rolls, total))
        }
        "m-slots" => ec::slots_core(inv, number(get(0))?).await,
        "m-pay" => {
            let to = user(arg(0)).await?;
            ec::pay_core(inv, &to, number(get(0))?).await
        }
        "m-clip" => sc::clip_core(inv, get(0), get(1)).await,
        "m-timing" => {
            let (every, secs, twice) = (number(get(0))?, number(get(1))?, yes_no(get(2))?);
            logic::validate_secs(secs)?;
            drop(fc::counting_setup_core(inv, None, None, Some(every), Some(twice)).await?);
            fc::trivia_setup_core(inv, Some(secs), None, false).await
        }
        "m-currency" => {
            let (n, s) = name_and_symbol(get(0))?;
            let [daily, bonus, days] = three(get(1))?;
            ec::setup_core(inv, ec::SetupArgs { name: Some(n), symbol: Some(s), daily: Some(daily), bonus: Some(bonus), max_streak: Some(days), slots_max: Some(number(get(2))?), trivia: Some(number(get(3))?), pay: None }).await
        }
        "m-item" => {
            let role = role_by_name(inv, get(3))?;
            let stock = (!get(4).trim().is_empty()).then(|| number(get(4))).transpose()?;
            ec::shop_add_core(inv, get(0), number(get(1))?, Some(get(2)), role, stock, true).await
        }
        "m-wallet" => {
            let who = user(arg(1)).await?;
            ec::adjust_core(inv, &who, number(get(0))?, arg(0)).await
        }
        "m-check" => ec::check_start_core(inv, number(arg(0))?, number(get(0))?, number(get(1))?).await,
        "m-art" => ac::setup_core(inv, ac::SetupArgs { day: Some(weekday(get(0))?), hour: Some(number(get(1))?), emoji: Some(get(2).to_string()), ..Default::default() }).await,
        "m-plat" => gc::setup_core(inv, gc::SetupArgs { enabled: None, channel: None, ping_role: None, clear_ping: false, platforms: Some(get(0).to_string()), kinds: None }).await,
        "m-feed" => {
            let platform = Platform::parse(arg(0)).ok_or_else(|| UserError("Start again from Add a feed.".into()))?;
            sc::add_core(inv, platform, get(0), number(arg(1))?, None, Some(get(1))).await
        }
        "m-filters" => {
            let a = sc::EditArgs { label: Some(get(0).to_string()), kinds: Some(get(1).to_string()), include: Some(get(2).to_string()), exclude: Some(get(3).to_string()), ..Default::default() };
            sc::edit_core(inv, number(arg(0))?, a).await
        }
        "m-template" => sc::edit_core(inv, number(arg(0))?, sc::EditArgs { template: Some(get(0).to_string()), ..Default::default() }).await,
        _ => Err(UserError("This pop-up is out of date. Open the panel again.".into()).into()),
    }
}

// ---- The command ----

/// Magic 8 ball, coin flip, dice and the Fun panel.
// No default permission: Discord applies it to the whole command, and members use the games. The panel checks for itself.
#[poise::command(slash_command, guild_only, subcommands("fun_panel", "eight_ball", "coinflip", "dice"))]
pub async fn fun(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Staff: post the Fun & Social panel in a channel.
#[poise::command(slash_command, guild_only, rename = "panel")]
async fn fun_panel(ctx: Context<'_>, #[description = "Channel to post it in"] #[channel_types("Text", "News")] channel: serenity::GuildChannel) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    let (e, rows) = home();
    channel.id.send_message(ctx.http(), CreateMessage::new().embed(e).components(rows)).await.map_err(|e| UserError(format!("I couldn't post in <#{}>: {e}", channel.id)))?;
    reply::send(ctx, reply::done(Tone::Panel, "Fun & Social panel posted", &[("Channel", format!("<#{}>", channel.id))], None)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks a screen against Discord's limits and returns the names its parts use.
    fn check(views: Views) -> Vec<String> {
        let rows = serde_json::to_value(&views.1).unwrap();
        let rows = rows.as_array().unwrap();
        assert!(rows.len() <= 5);
        let mut names = vec![];
        let mut ids = std::collections::HashSet::new();
        for r in rows {
            let parts = r["components"].as_array().unwrap();
            assert!(!parts.is_empty() && parts.len() <= 5);
            for c in parts {
                let id = c["custom_id"].as_str().unwrap();
                assert!(id.len() <= 100 && ids.insert(id.to_string()), "{id}");
                names.push(name_of_id(id.strip_prefix(PREFIX).unwrap()).to_string());
                if let Some(o) = c["options"].as_array() {
                    assert!(!o.is_empty() && o.len() <= 25);
                }
                if let Some(l) = c["label"].as_str() {
                    assert!(l.chars().count() <= 80);
                }
            }
        }
        names
    }

    #[test]
    fn screens_fit_discord_and_members_reach_only_member_screens() {
        let staff = |n: &[String]| n.iter().filter(|x| !MEMBER.contains(&x.as_str())).cloned().collect::<Vec<_>>();
        assert!(staff(&check(home())).is_empty());
        assert_eq!(staff(&check(games())), ["gset"]);
        assert!(staff(&check(trivia(0, 0))).is_empty());
        assert!(staff(&check((CreateEmbed::new(), eco_rows()))).iter().all(|n| n == "estaff"));
        assert_eq!(staff(&check(alerts_home())), ["feeds", "deals"]);
        let last = check(add_feed(Some(Platform::Kofi), Some(i64::MAX)));
        assert!(last.contains(&"m-feed".to_string()) && !check(add_feed(Some(Platform::Rss), None)).contains(&"m-feed".to_string()));
        assert!(staff(&last).len() == last.len(), "adding a feed is all staff");
    }

    #[test]
    fn trivia_offers_every_topic_and_difficulty() {
        assert_eq!(choices::<Category>(0).len(), Category::list().len());
        assert!(Category::list().len() <= 25);
        assert_eq!(choices::<Difficulty>(2).iter().filter(|c| c.2).count(), 1);
    }

    #[test]
    fn typed_values() {
        assert_eq!(number(" 1,250 ").unwrap(), 1250);
        assert!(number("ten").is_err());
        assert!(yes_no("Yes").unwrap() && !yes_no("n").unwrap() && yes_no("maybe").is_err());
        assert_eq!((weekday("sunday").unwrap(), weekday("Mon").unwrap()), (6, 0));
        assert!(weekday("s").is_err() && weekday("").is_err());
        assert_eq!(name_and_symbol("star dust ✨").unwrap(), ("star dust".into(), "✨".into()));
        assert!(name_and_symbol("coins").is_err());
        assert_eq!(three("100, 10,7").unwrap(), [100, 10, 7]);
        assert!(three("100, 10").is_err() && three("1,2,3,4").is_err());
    }

    #[test]
    fn command_shape() {
        assert!(fun().parameters.is_empty() && fun().subcommands.len() == 4);
        assert!(fun().default_member_permissions.is_empty(), "members use the games under /fun");
    }
}
