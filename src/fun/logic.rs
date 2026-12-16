//! Pure logic for the fun commands: dice, 8 ball, cute lines, counting rules and trivia questions.

use crate::reply::BAR;
use crate::utility::roles::logic::cut;
use crate::UserError;
use poise::serenity_prelude::{ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter};
use serde::Deserialize;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

/// A random number below `n` (`n` above zero), from the operating system's random seed.
pub fn rand_below(n: u64) -> u64 {
    RandomState::new().build_hasher().finish() % n.max(1)
}

pub fn pick<T>(items: &[T]) -> &T {
    &items[rand_below(items.len() as u64) as usize]
}

// ---- 8 ball ----

pub const EIGHT_BALL: [&str; 20] = [
    "It is certain.", "It is decidedly so.", "Without a doubt.", "Yes, definitely.", "You may rely on it.", "As I see it, yes.", "Most likely.", "Outlook good.", "Yes.", "Signs point to yes.",
    "Reply hazy, try again.", "Ask again later.", "Better not tell you now.", "Cannot predict now.", "Concentrate and ask again.",
    "Don't count on it.", "My reply is no.", "My sources say no.", "Outlook not so good.", "Very doubtful.",
];

pub fn eight_ball(question: &str) -> Result<CreateEmbed, UserError> {
    let q = question.trim();
    if q.is_empty() || q.chars().count() > 200 {
        return bad("Ask a question of up to 200 characters.");
    }
    Ok(CreateEmbed::new().colour(BAR).title("🎱 Magic 8 ball").description(format!("**{}**\n\n{}", cut(q.to_string(), 200), pick(&EIGHT_BALL))))
}

// ---- Coins and dice ----

pub fn coinflip() -> &'static str {
    if rand_below(2) == 0 { "Heads" } else { "Tails" }
}

/// `2d6+3`, `d20`, `4d8-1`, or just `20`: how many dice, how many sides, a flat add.
#[derive(Debug, PartialEq, Eq)]
pub struct Dice {
    pub count: u32,
    pub sides: u32,
    pub add: i64,
}

pub const MAX_DICE: u32 = 20;
pub const MAX_SIDES: u32 = 1000;

pub fn parse_dice(input: &str) -> Result<Dice, UserError> {
    let t: String = input.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    let fail = || bad("Use dice like d6, 2d20 or 3d8+2.");
    if t.is_empty() {
        return Ok(Dice { count: 1, sides: 6, add: 0 });
    }
    let (body, add) = match t.find(['+', '-']) {
        Some(i) => (&t[..i], t[i..].parse::<i64>().map_err(|_| UserError("Use dice like d6, 2d20 or 3d8+2.".into()))?),
        None => (t.as_str(), 0),
    };
    let (count, sides) = match body.split_once('d') {
        Some((c, s)) => (if c.is_empty() { Some(1) } else { c.parse().ok() }, s.parse().ok()),
        None => (Some(1), body.parse().ok()),
    };
    let (Some(count), Some(sides)) = (count, sides) else { return fail() };
    if !(1..=MAX_DICE).contains(&count) || !(2..=MAX_SIDES).contains(&sides) || add.abs() > 100_000 {
        return bad(&format!("Roll 1 to {MAX_DICE} dice with 2 to {MAX_SIDES} sides, and a bonus up to 100,000."));
    }
    Ok(Dice { count, sides, add })
}

pub fn roll(d: &Dice) -> (Vec<u32>, i64) {
    let rolls: Vec<u32> = (0..d.count).map(|_| rand_below(u64::from(d.sides)) as u32 + 1).collect();
    let total = rolls.iter().map(|r| i64::from(*r)).sum::<i64>() + d.add;
    (rolls, total)
}

pub fn dice_embed(d: &Dice, rolls: &[u32], total: i64) -> CreateEmbed {
    let add = match d.add {
        0 => String::new(),
        a if a > 0 => format!("+{a}"),
        a => a.to_string(),
    };
    let list = rolls.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
    CreateEmbed::new().colour(BAR).title(format!("🎲 {}d{}{add}", d.count, d.sides)).description(format!("**Total {total}**\nRolled {list}"))
}

// ---- Cute commands ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Cute {
    Snuggle,
    Pet,
    Hug,
    Boop,
    Cuddle,
    #[name = "High five"]
    HighFive,
    Wave,
    Poke,
}

impl Cute {
    pub const ALL: [Cute; 8] = [Cute::Snuggle, Cute::Pet, Cute::Hug, Cute::Boop, Cute::Cuddle, Cute::HighFive, Cute::Wave, Cute::Poke];

    pub fn icon(self) -> &'static str {
        match self {
            Cute::Snuggle => "🧸",
            Cute::Pet => "🐾",
            Cute::Hug => "🤗",
            Cute::Boop => "👉",
            Cute::Cuddle => "💞",
            Cute::HighFive => "🙌",
            Cute::Wave => "👋",
            Cute::Poke => "☝️",
        }
    }

    /// Lines with `{a}` (who does it) and `{b}` (who gets it).
    fn lines(self) -> [&'static str; 3] {
        match self {
            Cute::Snuggle => ["{a} snuggles up to {b}.", "{a} pulls {b} into the coziest snuggle.", "{a} and {b} snuggle under a warm blanket."],
            Cute::Pet => ["{a} gently pets {b}.", "{a} gives {b} some very good head pats.", "{a} pets {b}, and {b} looks happy."],
            Cute::Hug => ["{a} gives {b} a big hug.", "{a} hugs {b} tight.", "{a} wraps {b} in a warm hug."],
            Cute::Boop => ["{a} boops {b} on the nose.", "{a} sneaks up and boops {b}.", "Boop! {a} got {b}."],
            Cute::Cuddle => ["{a} cuddles {b}.", "{a} and {b} cuddle for a while.", "{a} curls up next to {b}."],
            Cute::HighFive => ["{a} high-fives {b}!", "{a} and {b} share a perfect high five.", "Smack! {a} high-fives {b}."],
            Cute::Wave => ["{a} waves at {b}.", "{a} waves hello to {b}.", "{a} gives {b} a big wave."],
            Cute::Poke => ["{a} pokes {b}.", "{a} gives {b} a little poke.", "{a} pokes {b}. Poke, poke."],
        }
    }
}

pub fn cute_embed(c: Cute, from: &str, to: &str) -> CreateEmbed {
    let line = pick(&c.lines()).replace("{a}", &format!("**{from}**")).replace("{b}", &format!("**{to}**"));
    CreateEmbed::new().colour(BAR).description(format!("{} {line}", c.icon()))
}

// ---- Counting ----

/// A counting message: only a whole number, nothing else.
pub fn parse_count(content: &str) -> Option<i64> {
    let t = content.trim();
    (!t.is_empty() && t.len() <= 15 && t.chars().all(|c| c.is_ascii_digit())).then(|| t.parse().ok()).flatten()
}

pub fn is_milestone(n: i64, every: i32) -> bool {
    every > 0 && n > 0 && n % i64::from(every) == 0
}

pub fn validate_every(n: i64) -> Result<i32, UserError> {
    if (10..=100_000).contains(&n) { Ok(n as i32) } else { bad("A milestone is every 10 to 100,000 numbers.") }
}

pub fn validate_secs(n: i64) -> Result<i32, UserError> {
    if (10..=60).contains(&n) { Ok(n as i32) } else { bad("Trivia answer time is 10 to 60 seconds.") }
}

// ---- Trivia ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Category {
    #[name = "Any"]
    Any,
    #[name = "General knowledge"]
    General,
    #[name = "Books"]
    Books,
    #[name = "Film"]
    Film,
    #[name = "Music"]
    Music,
    #[name = "Video games"]
    VideoGames,
    #[name = "Science and nature"]
    Science,
    #[name = "Computers"]
    Computers,
    #[name = "Mathematics"]
    Maths,
    #[name = "Sports"]
    Sports,
    #[name = "Geography"]
    Geography,
    #[name = "History"]
    History,
    #[name = "Animals"]
    Animals,
    #[name = "Anime and manga"]
    Anime,
    #[name = "Cartoons"]
    Cartoons,
}

impl Category {
    /// Open Trivia Database category number, `None` for any.
    pub fn id(self) -> Option<u32> {
        Some(match self {
            Category::Any => return None,
            Category::General => 9,
            Category::Books => 10,
            Category::Film => 11,
            Category::Music => 12,
            Category::VideoGames => 15,
            Category::Science => 17,
            Category::Computers => 18,
            Category::Maths => 19,
            Category::Sports => 21,
            Category::Geography => 22,
            Category::History => 23,
            Category::Animals => 27,
            Category::Anime => 31,
            Category::Cartoons => 32,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Difficulty {
    Any,
    Easy,
    Medium,
    Hard,
}

impl Difficulty {
    pub fn key(self) -> Option<&'static str> {
        match self {
            Difficulty::Any => None,
            Difficulty::Easy => Some("easy"),
            Difficulty::Medium => Some("medium"),
            Difficulty::Hard => Some("hard"),
        }
    }
}

/// Points for a right answer.
pub fn points(difficulty: &str) -> i64 {
    match difficulty {
        "hard" => 3,
        "medium" => 2,
        _ => 1,
    }
}

/// The question address (one question, percent-encoded text so no entities need decoding).
pub fn trivia_url(c: Category, d: Difficulty) -> String {
    let mut u = "https://opentdb.com/api.php?amount=1&type=multiple&encode=url3986".to_string();
    if let Some(id) = c.id() {
        u.push_str(&format!("&category={id}"));
    }
    if let Some(k) = d.key() {
        u.push_str(&format!("&difficulty={k}"));
    }
    u
}

#[derive(Debug, PartialEq)]
pub struct Question {
    pub category: String,
    pub difficulty: String,
    pub question: String,
    /// Right answer included, in the order shown.
    pub options: Vec<String>,
    pub correct_idx: usize,
}

#[derive(Deserialize)]
struct Api {
    response_code: i64,
    #[serde(default)]
    results: Vec<Raw>,
}

#[derive(Deserialize)]
struct Raw {
    category: String,
    difficulty: String,
    question: String,
    correct_answer: String,
    incorrect_answers: Vec<String>,
}

fn unescape(s: &str) -> String {
    reqwest::Url::parse(&format!("http://x/?q={s}")).ok().and_then(|u| u.query_pairs().next().map(|(_, v)| v.into_owned())).unwrap_or_else(|| s.to_string())
}

/// The question from an Open Trivia Database answer, with the right answer put in a random place.
pub fn parse_question(json: &[u8]) -> Result<Question, UserError> {
    let api: Api = serde_json::from_slice(json).map_err(|_| UserError("The trivia service sent something I couldn't read.".into()))?;
    let Some(r) = api.results.into_iter().next().filter(|_| api.response_code == 0) else {
        return bad(match api.response_code {
            1 => "There are no questions for that category and difficulty right now.",
            5 => "The trivia service is busy. Try again in a few seconds.",
            _ => "The trivia service has no question for me right now.",
        });
    };
    let right = unescape(&r.correct_answer);
    let mut options: Vec<String> = r.incorrect_answers.iter().map(|a| unescape(a)).collect();
    if options.is_empty() || options.len() > 4 {
        return bad("The trivia service sent a strange question.");
    }
    let at = rand_below(options.len() as u64 + 1) as usize;
    options.insert(at, right);
    Ok(Question { category: unescape(&r.category), difficulty: r.difficulty, question: unescape(&r.question), options, correct_idx: at })
}

const LETTERS: [&str; 5] = ["A", "B", "C", "D", "E"];

pub fn tv_id(game: i64, idx: usize) -> String {
    format!("fn:tv:{game}:{idx}")
}

/// `(game, choice)` from a button id.
pub fn parse_tv(id: &str) -> Option<(i64, usize)> {
    let mut it = id.strip_prefix("fn:tv:")?.split(':');
    let (g, i) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    it.next().is_none().then_some((g, i)).filter(|(_, i)| *i < 5)
}

pub fn question_embed(q: &Question, ends_unix: i64) -> CreateEmbed {
    let opts: Vec<String> = q.options.iter().enumerate().map(|(i, o)| format!("**{}** {}", LETTERS[i], cut(o.clone(), 200))).collect();
    CreateEmbed::new()
        .colour(BAR)
        .title(format!("🧠 {}", cut(q.question.clone(), 250)))
        .description(format!("{}\n\nAnswers close <t:{ends_unix}:R>. One answer each.", opts.join("\n")))
        .footer(CreateEmbedFooter::new(format!("{} // {} // {} point{}", q.category, q.difficulty, points(&q.difficulty), if points(&q.difficulty) == 1 { "" } else { "s" })))
}

pub fn answer_buttons(game: i64, options: &[String], done: bool) -> Vec<CreateActionRow> {
    let b: Vec<CreateButton> = options.iter().enumerate().map(|(i, o)| CreateButton::new(tv_id(game, i)).label(cut(format!("{}: {o}", LETTERS[i]), 80)).style(ButtonStyle::Secondary).disabled(done)).collect();
    vec![CreateActionRow::Buttons(b)]
}

/// The finished question: the right answer, how the room answered, and who got it.
pub fn reveal_embed(question: &str, options: &[String], correct: usize, counts: &[i64], winners: &[i64], pts: i64) -> CreateEmbed {
    let lines: Vec<String> = options.iter().enumerate().map(|(i, o)| format!("{} **{}** {} · {}", if i == correct { "✅" } else { "▫️" }, LETTERS[i], cut(o.clone(), 150), counts.get(i).copied().unwrap_or(0))).collect();
    let who = if winners.is_empty() { "Nobody got it.".to_string() } else { format!("Got it: {}", winners.iter().take(15).map(|u| format!("<@{u}>")).collect::<Vec<_>>().join(" ")) };
    CreateEmbed::new().colour(BAR).title(format!("🧠 {}", cut(question.to_string(), 250))).description(format!("{}\n\n{who}", lines.join("\n"))).footer(CreateEmbedFooter::new(format!("Each right answer scores {pts}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dice_notation() {
        assert_eq!(parse_dice("").unwrap(), Dice { count: 1, sides: 6, add: 0 });
        assert_eq!(parse_dice("d20").unwrap(), Dice { count: 1, sides: 20, add: 0 });
        assert_eq!(parse_dice("2d6+3").unwrap(), Dice { count: 2, sides: 6, add: 3 });
        assert_eq!(parse_dice(" 4D8 - 1 ").unwrap(), Dice { count: 4, sides: 8, add: -1 });
        assert_eq!(parse_dice("12").unwrap(), Dice { count: 1, sides: 12, add: 0 });
        for no in ["21d6", "0d6", "d1", "d1001", "abc", "2d", "2d6+x", "d6+999999"] {
            assert!(parse_dice(no).is_err(), "{no}");
        }
    }

    #[test]
    fn rolls_stay_in_range() {
        let d = Dice { count: 20, sides: 6, add: 2 };
        for _ in 0..50 {
            let (r, t) = roll(&d);
            assert!(r.len() == 20 && r.iter().all(|x| (1..=6).contains(x)));
            assert_eq!(t, r.iter().map(|x| i64::from(*x)).sum::<i64>() + 2);
        }
        let e = serde_json::to_value(dice_embed(&d, &[3, 4], 9)).unwrap();
        assert_eq!(e["title"], "🎲 20d6+2");
        assert!(["Heads", "Tails"].contains(&coinflip()));
        let seen: std::collections::HashSet<u64> = (0..200).map(|_| rand_below(4)).collect();
        assert_eq!(seen.len(), 4, "every value turns up");
    }

    #[test]
    fn eight_ball_and_cute() {
        assert!(eight_ball("  ").is_err() && eight_ball(&"x".repeat(201)).is_err());
        let e = serde_json::to_value(eight_ball("Will it work?").unwrap()).unwrap();
        assert!(e["description"].as_str().unwrap().starts_with("**Will it work?**"));
        for c in Cute::ALL {
            let e = serde_json::to_value(cute_embed(c, "Ana", "Bo")).unwrap();
            let d = e["description"].as_str().unwrap();
            assert!(d.contains("**Ana**") && d.contains("**Bo**") && !d.contains('{'), "{d}");
        }
    }

    #[test]
    fn counting_rules() {
        assert_eq!(parse_count("42"), Some(42));
        assert_eq!(parse_count(" 7 "), Some(7));
        for no in ["", "4 2", "42 lol", "-3", "1,000", "0x10", "9999999999999999", "five"] {
            assert_eq!(parse_count(no), None, "{no}");
        }
        assert!(is_milestone(100, 100) && is_milestone(300, 100) && !is_milestone(150, 100) && !is_milestone(0, 100) && !is_milestone(5, 0));
        assert!(validate_every(5).is_err() && validate_every(100).is_ok());
        assert!(validate_secs(9).is_err() && validate_secs(20).is_ok() && validate_secs(61).is_err());
    }

    #[test]
    fn trivia_questions_parse() {
        let json = br#"{"response_code":0,"results":[{"category":"Science%20%26%20Nature","type":"multiple","difficulty":"hard","question":"What%20is%202%2B2%3F","correct_answer":"4","incorrect_answers":["3","5","22"]}]}"#;
        let q = parse_question(json).unwrap();
        assert_eq!((q.category.as_str(), q.question.as_str(), q.difficulty.as_str()), ("Science & Nature", "What is 2+2?", "hard"));
        assert_eq!((q.options.len(), q.options[q.correct_idx].as_str()), (4, "4"));
        assert!(parse_question(br#"{"response_code":1,"results":[]}"#).unwrap_err().0.contains("no questions"));
        assert!(parse_question(br#"{"response_code":5,"results":[]}"#).unwrap_err().0.contains("busy"));
        assert!(parse_question(b"nope").is_err());
        assert_eq!(trivia_url(Category::Any, Difficulty::Any), "https://opentdb.com/api.php?amount=1&type=multiple&encode=url3986");
        assert!(trivia_url(Category::Music, Difficulty::Hard).ends_with("&category=12&difficulty=hard"));
        assert_eq!((points("easy"), points("medium"), points("hard")), (1, 2, 3));
    }

    #[test]
    fn trivia_ids_and_embeds() {
        assert_eq!(parse_tv(&tv_id(77, 3)), Some((77, 3)));
        for no in ["fn:tv:1", "fn:tv:x:1", "fn:tv:1:9", "fn:tv:1:1:1", "en:tv:1:1"] {
            assert_eq!(parse_tv(no), None, "{no}");
        }
        let q = Question { category: "Art".into(), difficulty: "easy".into(), question: "Q?".into(), options: vec!["a".into(), "b".into(), "c".into(), "d".into()], correct_idx: 2 };
        let e = serde_json::to_value(question_embed(&q, 1_800_000_000)).unwrap();
        assert!(e["description"].as_str().unwrap().contains("<t:1800000000:R>") && e["footer"]["text"].as_str().unwrap().contains("1 point"));
        let rows = serde_json::to_value(answer_buttons(5, &q.options, true)).unwrap();
        assert_eq!(rows[0]["components"].as_array().unwrap().len(), 4);
        assert_eq!(rows[0]["components"][0]["disabled"], true);
        let r = serde_json::to_value(reveal_embed("Q?", &q.options, 2, &[1, 0, 3, 0], &[9], 1)).unwrap();
        let d = r["description"].as_str().unwrap();
        assert!(d.contains("✅ **C** c · 3") && d.contains("<@9>"), "{d}");
        let none = serde_json::to_value(reveal_embed("Q?", &q.options, 0, &[], &[], 2)).unwrap();
        assert!(none["description"].as_str().unwrap().contains("Nobody got it."));
    }
}
