//! Pure logic for Art of the Week: validation, choosing the winner and the embed.

use crate::fun::logic::rand_below;
use crate::reply::BAR;
use crate::utility::roles::logic::cut;
use crate::UserError;
use poise::serenity_prelude::{CreateEmbed, CreateEmbedFooter, ReactionType};

/// How far back entries count.
pub const WINDOW_DAYS: i64 = 7;

/// A unicode emoji or a custom server emoji. Plain text is refused (Discord would reject the reaction).
pub fn validate_emoji(s: &str) -> Result<String, UserError> {
    let s = s.trim();
    let ok = match ReactionType::try_from(s.to_string()) {
        Ok(ReactionType::Custom { .. }) => true,
        Ok(ReactionType::Unicode(u)) => !u.is_empty() && u.chars().count() <= 8 && !u.is_ascii() && !u.chars().any(char::is_whitespace),
        _ => false,
    };
    if ok { Ok(s.to_string()) } else { Err(UserError("The voting reaction must be one emoji.".into())) }
}

pub fn validate_day(n: i64) -> Result<i32, UserError> {
    if (0..=6).contains(&n) { Ok(n as i32) } else { Err(UserError("The day is 0 (Monday) to 6 (Sunday).".into())) }
}

pub fn validate_hour(n: i64) -> Result<i32, UserError> {
    if (0..=23).contains(&n) { Ok(n as i32) } else { Err(UserError("The hour is 0 to 23.".into())) }
}

/// The entry with the most votes; a tie is settled at random.
pub fn winner(votes: &[usize]) -> Option<usize> {
    let best = *votes.iter().max()?;
    let tied: Vec<usize> = (0..votes.len()).filter(|i| votes[*i] == best).collect();
    Some(tied[rand_below(tied.len() as u64) as usize])
}

pub fn showcase_embed(artist: u64, caption: &str, image: &str, link: &str, votes: usize, emoji: &str) -> CreateEmbed {
    let mut text = format!("By <@{artist}>");
    if !caption.trim().is_empty() {
        text.push_str(&format!("\n\n{}", cut(caption.trim().to_string(), 500)));
    }
    text.push_str(&format!("\n\n[Original post]({link})"));
    CreateEmbed::new()
        .colour(BAR)
        .title("🎨 Art of the Week")
        .description(text)
        .image(image)
        .footer(CreateEmbedFooter::new(format!("{votes} vote{} {emoji}", if votes == 1 { "" } else { "s" })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_day_and_hour() {
        assert!(validate_emoji("⭐").is_ok() && validate_emoji("<:art:123456789012345678>").is_ok() && validate_emoji(" 🎨 ").is_ok());
        assert!(validate_emoji("abc").is_err() && validate_emoji("").is_err() && validate_emoji("⭐ ⭐").is_err());
        assert!(validate_day(0).is_ok() && validate_day(6).is_ok() && validate_day(7).is_err() && validate_day(-1).is_err());
        assert!(validate_hour(23).is_ok() && validate_hour(24).is_err());
    }

    #[test]
    fn most_votes_wins_and_ties_stay_among_the_best() {
        assert_eq!(winner(&[]), None);
        assert_eq!(winner(&[1, 5, 2]), Some(1));
        for _ in 0..30 {
            assert!(matches!(winner(&[3, 0, 3]), Some(0 | 2)));
        }
        assert_eq!(winner(&[0]), Some(0), "an entry with no votes can still be highlighted");
    }

    #[test]
    fn embed() {
        let e = serde_json::to_value(showcase_embed(7, "My cat", "https://cdn.discordapp.com/x.png", "https://discord.com/channels/1/2/3", 1, "⭐")).unwrap();
        let d = e["description"].as_str().unwrap();
        assert!(d.contains("<@7>") && d.contains("My cat") && d.contains("(https://discord.com/channels/1/2/3)"), "{d}");
        assert_eq!(e["footer"]["text"], "1 vote ⭐");
        assert_eq!(e["image"]["url"], "https://cdn.discordapp.com/x.png");
    }
}
