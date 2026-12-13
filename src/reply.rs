use crate::{Context, Error};
use poise::serenity_prelude::{CreateAllowedMentions, CreateEmbed, CreateEmbedFooter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Members,
    NamesVoice,
    Channels,
    Records,
    Config,
    Panel,
    Safety,
}

impl Tone {
    /// One colour for every bot embed (owner, 2026-11-23); tones kept so it can be split again.
    pub fn colour(self) -> u32 {
        BAR
    }
}

/// Owner's chosen bar colour, #BAA3FF.
pub const BAR: u32 = 0xbaa3ff;
/// Semantic bars from the staff-tools mockups; everything else uses `BAR`.
pub const RELAY_MEMBER: u32 = 0x23a55a;
pub const RELAY_STAFF: u32 = 0xeb459e;
pub const APPEAL: u32 = 0xf0b232;
pub const ACCEPTED: u32 = 0x248046;
pub const DENIED: u32 = 0xda373c;
pub const CLOSED: u32 = 0x4e5058;
const REFUSED: u32 = BAR;

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub fn done(tone: Tone, title: &str, lines: &[(&str, String)], footer: Option<&str>) -> CreateEmbed {
    let body: Vec<String> = lines.iter().map(|(l, v)| format!("**{l}** {}", cut(v, 1024))).collect();
    let mut e = CreateEmbed::new().colour(tone.colour()).title(title).description(cut(&body.join("\n"), 4096));
    if let Some(f) = footer {
        e = e.footer(CreateEmbedFooter::new(f));
    }
    e
}

pub fn refused(reason: &str, dm_skipped: bool) -> CreateEmbed {
    let footer = if dm_skipped { "Nothing was changed. No DM was sent." } else { "Nothing was changed." };
    CreateEmbed::new().colour(REFUSED).title("Can't do that").description(reason).footer(CreateEmbedFooter::new(footer))
}

pub fn list(tone: Tone, title: &str, intro: Option<&str>, groups: &[(&str, Vec<String>)]) -> CreateEmbed {
    let mut e = CreateEmbed::new().colour(tone.colour()).title(title);
    if let Some(i) = intro {
        e = e.description(i);
    }
    // Discord rejects empty field values.
    for (name, lines) in groups.iter().filter(|(_, l)| !l.is_empty()) {
        // Discord rejects empty field names too; a zero-width space passes.
        let mut chunk = String::new();
        let mut first = true;
        let push = |e: CreateEmbed, text: &str, first: &mut bool| {
            let n = if *first && !name.is_empty() { *name } else { "\u{200b}" };
            *first = false;
            e.field(n, text.to_string(), false)
        };
        for l in lines {
            let l = cut(l, 1024);
            if !chunk.is_empty() && chunk.chars().count() + 1 + l.chars().count() > 1024 {
                e = push(e, &chunk, &mut first);
                chunk.clear();
            }
            if !chunk.is_empty() {
                chunk.push('\n');
            }
            chunk.push_str(&l);
        }
        if !chunk.is_empty() {
            e = push(e, &chunk, &mut first);
        }
    }
    e
}

pub async fn send(ctx: Context<'_>, embed: CreateEmbed) -> Result<(), Error> {
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_fields_never_have_empty_names() {
        let e = list(Tone::Members, "T", None, &[("", vec!["a".into()]), ("Named", vec!["b".into()])]);
        let v = serde_json::to_value(e).unwrap();
        assert!(v["fields"].as_array().unwrap().iter().all(|f| !f["name"].as_str().unwrap().is_empty()));
        assert_eq!(v["fields"][1]["name"], "Named");
    }

    #[test]
    fn long_lists_are_split_not_cut() {
        let lines: Vec<String> = (0..20).map(|i| format!("{i:02} {}", "x".repeat(100))).collect();
        let v = serde_json::to_value(list(Tone::Members, "T", None, &[("Items", lines)])).unwrap();
        let fields = v["fields"].as_array().unwrap();
        assert!(fields.len() > 1, "split over several fields");
        let all: String = fields.iter().map(|f| f["value"].as_str().unwrap()).collect::<Vec<_>>().join("\n");
        assert!(all.contains("19 xxx"), "last line kept");
        assert!(fields.iter().all(|f| f["value"].as_str().unwrap().chars().count() <= 1024 && !f["name"].as_str().unwrap().is_empty()));
    }

    #[test]
    fn builders() {
        assert_eq!(Tone::Members.colour(), 0xbaa3ff);
        assert_eq!(Tone::Panel.colour(), 0xbaa3ff);
        assert_eq!(Tone::Safety.colour(), 0xbaa3ff);
        let e = serde_json::to_value(refused("That member's highest role is at or above yours.", true)).unwrap();
        assert_eq!(e["title"], "Can't do that");
        assert_eq!(e["footer"]["text"], "Nothing was changed. No DM was sent.");
        assert_eq!(e["color"], 0xbaa3ff);
        let e = serde_json::to_value(refused("x", false)).unwrap();
        assert_eq!(e["footer"]["text"], "Nothing was changed.");
        let d = serde_json::to_value(done(Tone::Members, "👢 Kicked username", &[("Case", "#12".into()), ("Reason", "x".repeat(2000))], Some("Logged to #mod-log"))).unwrap();
        let desc = d["description"].as_str().unwrap();
        assert!(desc.contains("**Case** #12"));
        assert_eq!(desc.lines().nth(1).unwrap().chars().count(), "**Reason** ".len() + 1024);
        assert_eq!(d["footer"]["text"], "Logged to #mod-log");
        let l = serde_json::to_value(list(Tone::Records, "📜 username — 4 cases", Some("Active warnings: 2"), &[("Recent", vec!["a".into(), "b".into()]), ("Big", vec!["y".repeat(2000)])])).unwrap();
        assert_eq!(l["fields"][0]["name"], "Recent");
        assert_eq!(l["fields"][0]["value"], "a\nb");
        assert_eq!(l["fields"][1]["value"].as_str().unwrap().chars().count(), 1024);
    }

    #[test]
    fn done_caps_description_and_list_skips_empty_groups() {
        let lines: Vec<(&str, String)> = (0..10).map(|_| ("L", "x".repeat(1024))).collect();
        let d = serde_json::to_value(done(Tone::Members, "t", &lines, None)).unwrap();
        assert_eq!(d["description"].as_str().unwrap().chars().count(), 4096);
        let l = serde_json::to_value(list(Tone::Records, "t", None, &[("Empty", vec![]), ("Full", vec!["a".into()])])).unwrap();
        assert_eq!(l["fields"].as_array().unwrap().len(), 1);
        assert_eq!(l["fields"][0]["name"], "Full");
    }
}
