pub mod appeals;
pub mod commands;
pub mod config;
pub mod handle;
pub mod ids;
pub mod logic;
pub mod modmail;
pub mod standby;
pub mod status;
pub mod sticky;
pub mod store;
pub mod transcript;

pub use handle::handle;

use crate::Data;
use poise::serenity_prelude::{self as serenity, Message};
use std::collections::HashMap;
use std::sync::Mutex;

/// In-memory staff state, shared through `Data`.
#[derive(Default)]
pub struct Runtime {
    /// Sticky-bar debounce generation per ticket channel.
    pub sticky: Mutex<HashMap<u64, u64>>,
    /// Status board debounce (home guild only).
    pub board: Mutex<status::BoardState>,
    /// Held while the board is edited or posted.
    pub board_post: tokio::sync::Mutex<()>,
}

impl Runtime {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The whole DM is the word `appeal`, any case.
fn is_appeal_keyword(s: &str) -> bool {
    s.trim().eq_ignore_ascii_case("appeal")
}

async fn appeals_enabled(data: &Data) -> bool {
    match store::get_settings(&data.db, data.home_guild.get() as i64).await {
        Ok(s) => s.appeals_enabled,
        Err(e) => {
            tracing::error!("staff settings read failed: {e}");
            false
        }
    }
}

/// DMs become modmail (or an appeal); plain messages in a ticket channel are stored as internal notes.
pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) {
    if msg.author.bot {
        return;
    }
    match msg.guild_id {
        None if is_appeal_keyword(&msg.content) && appeals_enabled(data).await => appeals::on_keyword(ctx, data, msg).await,
        None => modmail::on_dm(ctx, data, msg).await,
        Some(g) if g == data.home_guild => modmail::on_internal(ctx, data, msg).await,
        Some(_) => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn appeal_keyword_is_whole_message() {
        for s in ["appeal", " APPEAL\n", "Appeal"] {
            assert!(super::is_appeal_keyword(s), "{s}");
        }
        for s in ["appeal please", "appeals", "", "i want to appeal"] {
            assert!(!super::is_appeal_keyword(s), "{s}");
        }
    }
}
