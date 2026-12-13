//! Building blocks for the settings pages: fields, pickers, tabs and the per-tab fingerprint.
//! Labels, help text and headings passed in are trusted page markup; every value from
//! settings or Discord is escaped here.

use crate::web::auth::Staff;
use crate::web::html::esc;
use poise::serenity_prelude::ChannelType;
use std::collections::HashMap;

/// FNV-1a 64 of the values a tab showed, so a save can tell if they changed since (stable across restarts).
pub fn fingerprint(shown: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in shown.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

pub struct Tabs<'a> {
    pub path: &'a str,
    pub tabs: &'a [(&'a str, &'a str)],
    pub active: &'a str,
}

impl Tabs<'_> {
    pub fn html(&self) -> String {
        let links: String = self
            .tabs
            .iter()
            .map(|(k, label)| {
                let (on, cur) = if *k == self.active { (" on", r#" aria-current="page""#) } else { ("", "") };
                format!(r#"<a class="tab{on}" href="{}?tab={k}"{cur}>{label}</a>"#, self.path)
            })
            .collect();
        format!(r#"<nav class="tabs" aria-label="Sections">{links}</nav>"#)
    }
}

/// The tab named in the query, or the first one.
pub fn active_tab<'a>(tabs: &[(&'a str, &str)], q: Option<&str>) -> &'a str {
    tabs.iter().find(|(k, _)| Some(*k) == q).unwrap_or(&tabs[0]).0
}

/// One settings row: heading and help on the left (with an optional summary of current values), controls on the right.
pub fn row(h: &str, p: &str, sum: Option<&str>, body: &str) -> String {
    let sum = sum.map_or(String::new(), |s| format!(r#"<p class="sum">{s}</p>"#));
    format!(r#"<div class="row"><div><h3>{h}</h3><p>{p}</p>{sum}</div><div>{body}</div></div>"#)
}

pub fn field(id: &str, label: &str, control: &str) -> String {
    format!(r#"<div class="fld"><label class="f" for="{id}">{label}</label>{control}</div>"#)
}

/// A labelled group of chips or checkboxes (no single control to point a label at).
pub fn group(id: &str, label: &str, control: &str) -> String {
    format!(r#"<div class="fld"><span class="f" id="{id}">{label}</span><div role="group" aria-labelledby="{id}">{control}</div></div>"#)
}

pub fn select(id: &str, name: &str, opts: &[(String, String)], cur: &str) -> String {
    let o: String = opts.iter().map(|(v, l)| format!(r#"<option value="{}"{}>{}</option>"#, esc(v), if v == cur { " selected" } else { "" }, esc(l))).collect();
    format!(r#"<select class="in" id="{id}" name="{name}">{o}</select>"#)
}

pub fn num(id: &str, name: &str, v: i64, unit: &str) -> String {
    format!(r#"<span class="numf"><input class="in" type="number" id="{id}" name="{name}" value="{v}"> <span class="sub">{unit}</span></span>"#)
}

pub fn text(id: &str, name: &str, v: &str) -> String {
    format!(r#"<input class="in" type="text" id="{id}" name="{name}" value="{}">"#, esc(v))
}

pub fn area(id: &str, name: &str, v: &str, rows: u8) -> String {
    format!(r#"<textarea class="in" id="{id}" name="{name}" rows="{rows}">{}</textarea>"#, esc(v))
}

pub fn switch(name: &str, label: &str, sub: &str, on: bool) -> String {
    let sub = if sub.is_empty() { String::new() } else { format!(r#"<br><span class="sub">{sub}</span>"#) };
    format!(r#"<label class="sw"><span><span>{label}</span>{sub}</span><input type="checkbox" name="{name}" value="1"{}></label>"#, if on { " checked" } else { "" })
}

/// Chosen items as checked chips (`name:<id>`); the rest in an "add" select named `name`.
/// `sigil` is shown before names (`@` for roles, `#` for channels).
pub fn picker(name: &str, all: &[(i64, String)], chosen: &[i64], sigil: &str) -> String {
    let label = |id: i64| all.iter().find(|(i, _)| *i == id).map_or_else(|| format!("{sigil}deleted"), |(_, n)| format!("{sigil}{n}"));
    let chips: String = chosen.iter().map(|id| format!(r#"<label class="chip"><input type="checkbox" name="{name}:{id}" value="1" checked> {}</label>"#, esc(&label(*id)))).collect();
    let rest: String = all.iter().filter(|(i, _)| !chosen.contains(i)).map(|(i, n)| format!(r#"<option value="{i}">{}</option>"#, esc(&format!("{sigil}{n}")))).collect();
    let add = if rest.is_empty() { String::new() } else { format!(r#"<select class="in add-pick" name="{name}" data-add="{name}" aria-label="Add"><option value="">+ Add…</option>{rest}</select>"#) };
    format!(r#"<div class="chips">{chips}{add}</div>"#)
}

/// Ids picked with [`picker`]: ticked chips plus the add select's value. Sorted, no repeats.
/// Only ids the page offered (`allowed`) or already saved (`cur`) count, so a crafted form
/// can't point a setting at another server's channel or role.
pub fn picked(form: &HashMap<String, String>, name: &str, allowed: &[(i64, String)], cur: &[i64]) -> Vec<i64> {
    let prefix = format!("{name}:");
    let mut v: Vec<i64> = form.keys().filter_map(|k| k.strip_prefix(&prefix)?.parse().ok()).collect();
    if let Some(x) = form.get(name).and_then(|x| x.parse().ok()) {
        v.push(x);
    }
    v.retain(|x| cur.contains(x) || allowed.iter().any(|(i, _)| i == x));
    v.sort_unstable();
    v.dedup();
    v
}

/// A checkbox chip for each fixed option (`name:<value>`).
pub fn checks(name: &str, all: &[(&str, &str)], chosen: &[String]) -> String {
    let c: String = all.iter().map(|(v, l)| format!(r#"<label class="chip"><input type="checkbox" name="{name}:{v}" value="1"{}> {l}</label>"#, if chosen.iter().any(|c| c == v) { " checked" } else { "" })).collect();
    format!(r#"<div class="chips">{c}</div>"#)
}

/// The options ticked with [`checks`], in `all` order.
pub fn checked(form: &HashMap<String, String>, name: &str, all: &[(&str, &str)]) -> Vec<String> {
    all.iter().filter(|(v, _)| form.contains_key(&format!("{name}:{v}"))).map(|(v, _)| v.to_string()).collect()
}

/// A number field's value, if it parses.
pub fn int(form: &HashMap<String, String>, name: &str) -> Option<i64> {
    form.get(name).and_then(|v| v.trim().parse().ok())
}

pub fn on(form: &HashMap<String, String>, name: &str) -> bool {
    form.contains_key(name)
}

fn channels_of(staff: &Staff, kind: ChannelType) -> Vec<(i64, String)> {
    let Some(g) = staff.bot.ctx.cache.guild(staff.bot.data.home_guild) else { return vec![] };
    let mut v: Vec<_> = g.channels.values().filter(|c| c.kind == kind).map(|c| (c.position, c.id.get() as i64, c.name.to_string())).collect();
    v.sort_by_key(|c| c.0);
    v.into_iter().map(|(_, id, n)| (id, n)).collect()
}

pub fn text_channels(staff: &Staff) -> Vec<(i64, String)> {
    channels_of(staff, ChannelType::Text)
}

pub fn voice_channels(staff: &Staff) -> Vec<(i64, String)> {
    channels_of(staff, ChannelType::Voice)
}

pub fn categories(staff: &Staff) -> Vec<(i64, String)> {
    channels_of(staff, ChannelType::Category)
}

/// A single-channel select with a "not set" first option; values are ids, `""` for none.
pub fn channel_select(id: &str, name: &str, all: &[(i64, String)], cur: Option<i64>, sigil: &str) -> String {
    let mut opts = vec![(String::new(), "— not set —".to_string())];
    opts.extend(all.iter().map(|(i, n)| (i.to_string(), format!("{sigil}{n}"))));
    if let Some(c) = cur.filter(|c| !all.iter().any(|(i, _)| i == c)) {
        opts.push((c.to_string(), format!("{sigil}deleted")));
    }
    select(id, name, &opts, &cur.map_or(String::new(), |c| c.to_string()))
}

/// The id chosen in a [`channel_select`], `None` for "not set". An id the page did not offer
/// (and is not the saved one) leaves the setting as it is.
pub fn chosen(form: &HashMap<String, String>, name: &str, allowed: &[(i64, String)], cur: Option<i64>) -> Option<i64> {
    match form.get(name).map(String::as_str) {
        None | Some("") => None,
        Some(v) => match v.parse::<i64>() {
            Ok(id) if Some(id) == cur || allowed.iter().any(|(i, _)| *i == id) => Some(id),
            _ => cur,
        },
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn fingerprint_is_stable() {
        assert_eq!(fingerprint("abc"), "e71fa2190541574b");
        assert_ne!(fingerprint("abc"), fingerprint("abd"));
    }

    #[test]
    fn field_ties_label_to_control() {
        let h = field("x", "Days", &num("x", "days", 3, "days"));
        assert!(h.contains(r#"<label class="f" for="x">Days</label>"#) && h.contains(r#"id="x""#));
    }

    #[test]
    fn select_marks_current_and_escapes() {
        let h = select("s", "s", &[("a".into(), "<b>".into()), ("c".into(), "C".into())], "c");
        assert!(h.contains("&lt;b&gt;") && h.contains(r#"<option value="c" selected>C</option>"#));
    }

    #[test]
    fn picked_merges_chips_and_select() {
        let f: HashMap<String, String> = [("r:5", "1"), ("r:3", "1"), ("r", "7"), ("r:x", "1"), ("rr:9", "1")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let all: Vec<(i64, String)> = [3, 5, 7].iter().map(|i| (*i, String::new())).collect();
        assert_eq!(picked(&f, "r", &all, &[]), vec![3, 5, 7]);
    }

    #[test]
    fn picks_outside_the_offered_list_are_ignored() {
        let f: HashMap<String, String> = [("r:5", "1"), ("r:99", "1"), ("r:8", "1"), ("c", "99")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let all = vec![(5, "a".to_string())];
        // 99 is not offered (another server's channel); 8 is not offered but already saved, so it stays.
        assert_eq!(picked(&f, "r", &all, &[8]), vec![5, 8]);
        assert_eq!(chosen(&f, "c", &all, Some(5)), Some(5));
        assert_eq!(chosen(&f, "c", &all, None), None);
    }

    #[test]
    fn active_tab_defaults_to_first() {
        let t = [("logs", "Log channels"), ("dm", "DM messages")];
        assert_eq!(active_tab(&t, Some("dm")), "dm");
        assert_eq!(active_tab(&t, Some("nope")), "logs");
        assert_eq!(active_tab(&t, None), "logs");
    }

    #[test]
    fn tabs_mark_current() {
        let h = Tabs { path: "/cases", tabs: &[("logs", "Log channels"), ("dm", "DM messages")], active: "dm" }.html();
        assert!(h.contains(r#"href="/cases?tab=dm" aria-current="page""#));
        assert_eq!(h.matches("aria-current").count(), 1);
    }
}
