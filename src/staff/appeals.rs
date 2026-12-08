//! Appeals (Task 7 fills this in).
use crate::Data;
use poise::serenity_prelude::{self as serenity, Message};

/// A member DMed the `appeal` keyword while appeals are on.
pub async fn on_keyword(_ctx: &serenity::Context, _data: &Data, _msg: &Message) {}
