//! Economy: currency settings, the shop, wallets and activity checks.

use super::form::{channel_select, chosen, field, int, num, on, row, select, switch, text, text_channels};
use super::permissions::assignable_roles;
use super::roles::table;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::economy::commands as ec;
use crate::economy::logic::money;
use crate::economy::store;
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct EconomyPage;

fn rm(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

impl TabbedPage for EconomyPage {
    const PATH: &'static str = "/economy";
    const TITLE: &'static str = "Economy";
    const SUB: &'static str = "The server currency, shop, wallets and activity checks.";
    const NAV: NavItem = NavItem::Economy;
    const AREA: &'static str = "Economy";
    const TABS: &'static [(&'static str, &'static str)] = &[("currency", "Currency"), ("shop", "Shop"), ("wallets", "Wallets"), ("checks", "Activity check")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let names = Names::of(staff);
        let s = store::settings(&state.db, gid).await?;
        Ok(match tab {
            "currency" => {
                let body = field("en", "Currency name", &text("en", "en", &s.name))
                    + &field("es", "Symbol (an emoji)", &text("es", "es", &s.symbol))
                    + &field("ed", "Daily reward", &num("ed", "ed", s.daily_amount.into(), &s.name))
                    + &field("eb", "Extra for each streak day", &num("eb", "eb", s.daily_bonus.into(), &s.name))
                    + &field("em", "Streak days that add a bonus", &num("em", "em", s.daily_max_streak.into(), "days"))
                    + &field("el", "Biggest slots bet", &num("el", "el", s.slots_max_bet.into(), &s.name))
                    + &field("et", "Earned by a trivia winner for each point (0 for nothing)", &num("et", "et", s.trivia_per_point.into(), &s.name))
                    + &switch("ep", "Members can pay each other", "", s.pay_enabled);
                View {
                    html: row("Currency", "Members earn it from /coins daily, trivia and activity checks, and spend it in the shop and on slots. It is separate from points, which only staff and events give out.", None, &body),
                    shown: format!("{}|{}|{}|{}|{}|{}|{}|{}", s.name, s.symbol, s.daily_amount, s.daily_bonus, s.daily_max_streak, s.slots_max_bet, s.trivia_per_point, s.pay_enabled),
                    editable: true,
                }
            }
            "shop" => {
                let items = store::items(&state.db, gid).await?;
                let roles = assignable_roles(staff);
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|i| {
                        vec![
                            format!("#{} {}", i.id, esc(&i.name)),
                            esc(&money(&s.symbol, &s.name, i.price)),
                            i.role_id.map_or("—".into(), |r| esc(&names.role(r))),
                            i.stock.map_or("No limit".into(), |n| n.to_string()),
                            rm(&format!("rm{}", i.id)),
                        ]
                    })
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">Nothing for sale yet.</p>"#.to_string() } else { table(&[("Item", false), ("Price", true), ("Role", false), ("Stock", false), ("", false)], &rows) };
                let mut opts = vec![(String::new(), "No role (staff hand it over)".to_string())];
                opts.extend(roles.iter().map(|(id, n)| (id.to_string(), format!("@{n}"))));
                let add = field("sn", "Name (an existing name is replaced)", &text("sn", "sn", ""))
                    + &field("sp", "Price", &num("sp", "sp", 100, &s.name))
                    + &field("sd", "Description (optional)", &text("sd", "sd", ""))
                    + &field("sr", "Role the buyer gets", &select("sr", "sr", &opts, ""))
                    + &field("ss", "How many can be sold (leave empty for no limit)", &text("ss", "ss", ""));
                View {
                    html: row("For sale", "Members buy with /shop buy. Role items give the role at once; other items go to the buyer's inventory, and /coins use tells the staff to hand it over.", None, &list) + &row("Add an item", "Fill in the name to add it. The shop holds up to 25 items.", None, &add),
                    shown: format!("{:?}", items.iter().map(|i| (i.id, &i.name, i.price, i.stock)).collect::<Vec<_>>()),
                    editable: true,
                }
            }
            "wallets" => {
                let top = store::top(&state.db, gid, 25).await?;
                let rows: Vec<Vec<String>> = top.iter().map(|(u, b)| vec![esc(&names.user(*u)), esc(&money(&s.symbol, &s.name, *b))]).collect();
                let board = if rows.is_empty() { r#"<p class="sub">No wallets yet.</p>"#.to_string() } else { table(&[("Member", false), ("Balance", true)], &rows) };
                let mut who: Vec<(String, String)> = names.users.iter().map(|(id, n)| (id.to_string(), n.clone())).collect();
                who.sort_by_key(|(_, n)| n.to_lowercase());
                let modes = vec![("give".to_string(), "Give".to_string()), ("take".to_string(), "Take".to_string()), ("set".to_string(), "Set to".to_string())];
                let adj = field("wu", "Member", &select("wu", "wu", &[vec![(String::new(), "Choose a member".to_string())], who].concat(), "")) + &field("wm", "What to do", &select("wm", "wm", &modes, "give")) + &field("wa", "Amount", &num("wa", "wa", 0, &s.name));
                View {
                    html: row("Richest members", "The top 25 wallets.", None, &board) + &row("Change a wallet", "Pick a member and an amount; leave the member empty to change nothing. Every change is written to the change log.", None, &adj),
                    shown: format!("{top:?}"),
                    editable: true,
                }
            }
            _ => {
                let chans = text_channels(staff);
                let body = field("ac", "Channel", &channel_select("ac", "ac", &chans, None, "#")) + &field("ar", "Reward for checking in", &num("ar", "ar", 25, &s.name)) + &field("am", "Minutes it stays open", &num("am", "am", 10, "minutes")) + &switch("ag", "Post the check when I save", "", false);
                View { html: row("Activity check", "Posts a message with a button. Each member who presses it before time runs out earns the reward once.", None, &body), shown: String::new(), editable: true }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let s = store::settings(&state.db, gid).await?;
        match tab {
            "currency" => {
                let a = ec::SetupArgs {
                    name: form.get("en").filter(|v| **v != s.name).cloned(),
                    symbol: form.get("es").filter(|v| **v != s.symbol).cloned(),
                    daily: int(form, "ed").filter(|v| *v != i64::from(s.daily_amount)),
                    bonus: int(form, "eb").filter(|v| *v != i64::from(s.daily_bonus)),
                    max_streak: int(form, "em").filter(|v| *v != i64::from(s.daily_max_streak)),
                    slots_max: int(form, "el").filter(|v| *v != i64::from(s.slots_max_bet)),
                    trivia: int(form, "et").filter(|v| *v != i64::from(s.trivia_per_point)),
                    pay: Some(on(form, "ep")).filter(|v| *v != s.pay_enabled),
                };
                let changed = a.name.is_some() || a.symbol.is_some() || a.daily.is_some() || a.bonus.is_some() || a.max_streak.is_some() || a.slots_max.is_some() || a.trivia.is_some() || a.pay.is_some();
                if changed {
                    let _ = ec::setup_core(inv, a).await?;
                    done.push("Currency settings saved".into());
                }
            }
            "shop" => {
                for i in store::items(&state.db, gid).await? {
                    if on(form, &format!("rm{}", i.id)) {
                        let _ = ec::shop_remove_core(inv, &format!("#{}", i.id)).await?;
                        done.push(format!("{} removed from the shop", i.name));
                    }
                }
                let name = form.get("sn").map(|n| n.trim()).unwrap_or("");
                if !name.is_empty() {
                    let role = form.get("sr").and_then(|r| r.parse::<i64>().ok());
                    let stock = form.get("ss").map(|v| v.trim()).filter(|v| !v.is_empty()).map(|v| v.parse::<i64>().map_err(|_| crate::UserError("Stock must be a number.".into()))).transpose()?;
                    let desc = form.get("sd").map(|d| d.as_str()).filter(|d| !d.trim().is_empty());
                    let _ = ec::shop_add_core(inv, name, int(form, "sp").unwrap_or(0), desc, role, stock, true).await?;
                    done.push(format!("{name} saved to the shop"));
                }
            }
            "wallets" => {
                if let Some(u) = form.get("wu").and_then(|u| u.parse::<u64>().ok()) {
                    let user = staff.bot.ctx.http.get_user(poise::serenity_prelude::UserId::new(u)).await?;
                    let mode = form.get("wm").map_or("give", String::as_str);
                    let _ = ec::adjust_core(inv, &user, int(form, "wa").unwrap_or(0), mode).await?;
                    done.push(format!("Wallet changed for {}", user.name));
                }
            }
            _ => {
                if on(form, "ag") {
                    let chans = text_channels(staff);
                    let Some(ch) = chosen(form, "ac", &chans, None) else { return Err(crate::UserError("Pick a channel for the check.".into()).into()) };
                    let _ = ec::check_start_core(inv, ch, int(form, "ar").unwrap_or(0), int(form, "am").unwrap_or(10)).await?;
                    done.push("Activity check posted".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<EconomyPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<EconomyPage>(&staff, &state, &q, &form).await
}
