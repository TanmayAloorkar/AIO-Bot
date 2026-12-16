//! Pure logic for the economy: amounts, daily streaks, slots and the embeds.

use crate::fun::logic::rand_below;
use crate::reply::BAR;
use crate::utility::members::render::fmt_count;
use crate::utility::roles::logic::cut;
use crate::UserError;
use poise::serenity_prelude::{ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter};

/// No wallet can hold more than this.
pub const MAX_BALANCE: i64 = 1_000_000_000_000;
pub const MAX_PAY: i64 = 1_000_000;
pub const MAX_SHOP_ITEMS: i64 = 25;
pub const DAILY_WAIT_HOURS: i64 = 20;
/// Miss a day by more than this and the streak starts over.
pub const STREAK_KEEP_HOURS: i64 = 48;

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

/// "🪙 1,250 coins".
pub fn money(symbol: &str, name: &str, n: i64) -> String {
    format!("{symbol} {} {name}", fmt_count(n.max(0) as u64))
}

pub fn validate_name(n: &str) -> Result<String, UserError> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 20 || n.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '@' | '#' | '`' | '*' | '_')) {
        return bad("The currency name is 1 to 20 characters, with no mentions or formatting marks.");
    }
    Ok(n.to_string())
}

/// An emoji or a short symbol: up to 40 characters (room for a custom emoji), nothing that mentions anyone.
pub fn validate_symbol(s: &str) -> Result<String, UserError> {
    let s = s.trim();
    let custom = s.starts_with("<:") || s.starts_with("<a:");
    if s.is_empty() || s.chars().count() > 40 || s.chars().any(char::is_control) || s.contains('@') || (s.contains('<') && !custom) || s.contains('`') {
        return bad("The symbol is an emoji or up to a few characters.");
    }
    Ok(s.to_string())
}

pub fn validate_amount(n: i64, max: i64) -> Result<i64, UserError> {
    if (1..=max).contains(&n) { Ok(n) } else { bad(&format!("Use an amount from 1 to {}.", fmt_count(max as u64))) }
}

/// A setting between `lo` and `hi`.
pub fn validate_between(what: &str, n: i64, lo: i64, hi: i64) -> Result<i32, UserError> {
    if (lo..=hi).contains(&n) { Ok(n as i32) } else { bad(&format!("{what} is {} to {}.", fmt_count(lo as u64), fmt_count(hi as u64))) }
}

pub fn validate_item(name: &str, description: &str, price: i64, stock: Option<i64>) -> Result<(String, String, i64, Option<i32>), UserError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(|c| c.is_control() || c == '#') {
        return bad("An item name is 1 to 40 characters.");
    }
    if description.chars().count() > 200 {
        return bad("An item description is at most 200 characters.");
    }
    let price = validate_amount(price, MAX_BALANCE)?;
    let stock = match stock {
        Some(s) if !(0..=1_000_000).contains(&s) => return bad("Stock is 0 to 1,000,000."),
        s => s.map(|s| s as i32),
    };
    Ok((name.to_string(), description.trim().to_string(), price, stock))
}

/// What a daily claim pays: the base plus a bonus for each day of the streak after the first, up to the cap.
pub fn daily_pay(base: i32, bonus: i32, max_streak: i32, streak: i32) -> i64 {
    i64::from(base) + i64::from(bonus) * i64::from((streak - 1).clamp(0, (max_streak - 1).max(0)))
}

// ---- Slots ----

pub const REELS: [&str; 6] = ["🍒", "🍋", "🔔", "⭐", "💎", "7️⃣"];
/// What three of a kind pays, as a multiple of the bet, in the order of `REELS`.
const TRIPLE: [i64; 6] = [5, 8, 12, 20, 40, 100];

pub fn spin() -> [usize; 3] {
    [rand_below(6) as usize, rand_below(6) as usize, rand_below(6) as usize]
}

/// The money paid back for a spin: three of a kind pays by symbol; exactly two cherries return the bet.
pub fn slots_payout(reels: [usize; 3], bet: i64) -> i64 {
    if reels[0] == reels[1] && reels[1] == reels[2] {
        return bet * TRIPLE[reels[0]];
    }
    if reels.iter().filter(|r| **r == 0).count() == 2 {
        return bet;
    }
    0
}

/// Share of every bet paid back over all 216 outcomes, in percent.
pub fn slots_return_percent() -> f64 {
    let mut total = 0;
    for a in 0..6 {
        for b in 0..6 {
            for c in 0..6 {
                total += slots_payout([a, b, c], 100);
            }
        }
    }
    total as f64 / 216.0
}

pub fn slots_embed(symbol: &str, name: &str, reels: [usize; 3], bet: i64, paid: i64, balance: i64) -> CreateEmbed {
    let line = reels.iter().map(|r| REELS[*r]).collect::<Vec<_>>().join(" ");
    let result = match paid {
        0 => format!("No luck. You lose {}.", money(symbol, name, bet)),
        p if p == bet => "Two cherries. Your bet comes back.".to_string(),
        p => format!("You win {}!", money(symbol, name, p - bet)),
    };
    CreateEmbed::new().colour(BAR).title("🎰 Slots").description(format!("# {line}\n{result}")).footer(CreateEmbedFooter::new(format!("Balance {}", money(symbol, name, balance))))
}

// ---- Embeds ----

pub fn balance_embed(symbol: &str, name: &str, who: &str, balance: i64, earned: i64, streak: i32) -> CreateEmbed {
    CreateEmbed::new()
        .colour(BAR)
        .title(format!("{symbol} {who}'s wallet"))
        .description(format!("**Balance** {}\n**Earned in total** {}\n**Daily streak** {streak} day{}", money(symbol, name, balance), money(symbol, name, earned), if streak == 1 { "" } else { "s" }))
}

pub struct ShopLine {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub price: i64,
    pub role_id: Option<i64>,
    pub stock: Option<i32>,
    pub enabled: bool,
}

pub fn shop_embed(symbol: &str, name: &str, items: &[ShopLine]) -> CreateEmbed {
    let lines: Vec<String> = items
        .iter()
        .filter(|i| i.enabled)
        .map(|i| {
            let stock = match i.stock {
                Some(0) => " · sold out".to_string(),
                Some(s) => format!(" · {s} left"),
                None => String::new(),
            };
            let role = i.role_id.map_or(String::new(), |r| format!(" · gives <@&{r}>"));
            let d = if i.description.is_empty() { String::new() } else { format!("\n{}", cut(i.description.clone(), 200)) };
            format!("**{}** · {}{role}{stock}{d}", cut(i.name.clone(), 40), money(symbol, name, i.price))
        })
        .collect();
    let mut e = CreateEmbed::new().colour(BAR).title("🛒 Shop");
    e = if lines.is_empty() { e.description("Nothing for sale yet.") } else { e.description(cut(lines.join("\n\n"), 4000)).footer(CreateEmbedFooter::new("Buy with /shop buy")) };
    e
}

// ---- Activity checks ----

pub fn check_id(id: i64) -> String {
    format!("ec:ck:{id}")
}

pub fn parse_check(s: &str) -> Option<i64> {
    s.strip_prefix("ec:ck:")?.parse().ok()
}

pub fn check_embed(symbol: &str, name: &str, reward: i64, ends_unix: i64, closed: Option<i64>) -> CreateEmbed {
    let e = CreateEmbed::new().colour(BAR).title("✅ Activity check");
    match closed {
        None => e.description(format!("Press the button to check in and earn {}.\nCloses <t:{ends_unix}:R>.", money(symbol, name, reward))),
        Some(n) => e.description(format!("The check is over. **{n}** member{} checked in and earned {} each.", if n == 1 { "" } else { "s" }, money(symbol, name, reward))),
    }
}

pub fn check_buttons(id: i64, done: bool) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![CreateButton::new(check_id(id)).label("I'm here").style(ButtonStyle::Success).disabled(done)])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_validation() {
        assert_eq!(money("🪙", "coins", 1250), "🪙 1,250 coins");
        assert_eq!(money("🪙", "coins", -5), "🪙 0 coins");
        assert!(validate_name("Star dust").is_ok() && validate_name("").is_err() && validate_name(&"x".repeat(21)).is_err() && validate_name("@everyone").is_err() && validate_name("a*b").is_err());
        assert!(validate_symbol("🪙").is_ok() && validate_symbol("<:coin:123456789012345678>").is_ok() && validate_symbol("@x").is_err() && validate_symbol("<@1>").is_err() && validate_symbol("").is_err());
        assert!(validate_amount(5, 10).is_ok() && validate_amount(0, 10).is_err() && validate_amount(11, 10).is_err());
        assert_eq!(validate_between("Daily", 100, 1, 1000).unwrap(), 100);
        assert!(validate_between("Daily", 0, 1, 1000).is_err());
        let (n, d, p, s) = validate_item(" Cookie ", " tasty ", 50, Some(3)).unwrap();
        assert_eq!((n.as_str(), d.as_str(), p, s), ("Cookie", "tasty", 50, Some(3)));
        assert!(validate_item("", "", 5, None).is_err() && validate_item("x", "", 0, None).is_err() && validate_item("#1", "", 5, None).is_err() && validate_item("x", "", 5, Some(-1)).is_err());
    }

    #[test]
    fn daily_pay_grows_with_the_streak_up_to_the_cap() {
        assert_eq!((daily_pay(100, 10, 7, 1), daily_pay(100, 10, 7, 2), daily_pay(100, 10, 7, 7), daily_pay(100, 10, 7, 30)), (100, 110, 160, 160));
        assert_eq!(daily_pay(100, 10, 1, 5), 100, "a cap of one day means no bonus");
        assert_eq!(daily_pay(100, 10, 7, 0), 100);
    }

    #[test]
    fn slots_pay_a_fair_house_edge() {
        assert_eq!(slots_payout([4, 4, 4], 10), 400);
        assert_eq!(slots_payout([0, 0, 0], 10), 50);
        assert_eq!(slots_payout([0, 0, 3], 10), 10, "two cherries give the bet back");
        assert_eq!(slots_payout([0, 3, 0], 10), 10);
        assert_eq!(slots_payout([0, 3, 3], 10), 0);
        assert_eq!(slots_payout([1, 1, 2], 10), 0);
        let rtp = slots_return_percent();
        assert!(rtp > 85.0 && rtp < 100.0, "pays back {rtp}% — must stay under 100 or the currency inflates");
        for _ in 0..50 {
            assert!(spin().iter().all(|r| *r < 6));
        }
    }

    #[test]
    fn embeds_and_ids() {
        let e = serde_json::to_value(slots_embed("🪙", "coins", [4, 4, 4], 10, 400, 500)).unwrap();
        assert!(e["description"].as_str().unwrap().contains("💎 💎 💎") && e["description"].as_str().unwrap().contains("You win 🪙 390 coins"), "{e}");
        let lose = serde_json::to_value(slots_embed("🪙", "coins", [1, 2, 3], 10, 0, 90)).unwrap();
        assert!(lose["description"].as_str().unwrap().contains("No luck"));
        let b = serde_json::to_value(balance_embed("🪙", "coins", "Ana", 5, 9, 1)).unwrap();
        assert!(b["description"].as_str().unwrap().contains("1 day") && !b["description"].as_str().unwrap().contains("1 days"));
        let items = vec![
            ShopLine { id: 1, name: "VIP".into(), description: "A role".into(), price: 500, role_id: Some(7), stock: Some(2), enabled: true },
            ShopLine { id: 2, name: "Hidden".into(), description: String::new(), price: 5, role_id: None, stock: None, enabled: false },
            ShopLine { id: 3, name: "Gone".into(), description: String::new(), price: 5, role_id: None, stock: Some(0), enabled: true },
        ];
        let s = serde_json::to_value(shop_embed("🪙", "coins", &items)).unwrap();
        let d = s["description"].as_str().unwrap();
        assert!(d.contains("**VIP** · 🪙 500 coins · gives <@&7> · 2 left") && d.contains("sold out") && !d.contains("Hidden"), "{d}");
        assert!(serde_json::to_value(shop_embed("🪙", "coins", &[])).unwrap()["description"].as_str().unwrap().contains("Nothing for sale"));
        assert_eq!(parse_check(&check_id(42)), Some(42));
        assert_eq!((parse_check("ec:ck:x"), parse_check("fn:tv:1:1")), (None, None));
        let c = serde_json::to_value(check_embed("🪙", "coins", 25, 1_800_000_000, None)).unwrap();
        assert!(c["description"].as_str().unwrap().contains("<t:1800000000:R>"));
        let done = serde_json::to_value(check_embed("🪙", "coins", 25, 0, Some(1))).unwrap();
        assert!(done["description"].as_str().unwrap().contains("**1** member checked in"));
        assert_eq!(serde_json::to_value(check_buttons(3, true)).unwrap()[0]["components"][0]["disabled"], true);
    }
}
