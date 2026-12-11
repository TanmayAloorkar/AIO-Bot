use crate::{Context, Data, Error, UserError};
use poise::serenity_prelude::{self as serenity, GuildId, User};

/// Who is acting, in which guild. Built from a slash command or (later) a component interaction.
pub struct Invoker<'a> {
    pub ctx: &'a serenity::Context,
    pub data: &'a Data,
    pub guild_id: GuildId,
    pub user: User,
    /// Where the action came from, for the change log.
    pub source: crate::changes::Source,
}

impl<'a> Invoker<'a> {
    pub fn from_poise(ctx: Context<'a>) -> Result<Self, Error> {
        let guild_id = ctx.guild_id().ok_or_else(|| UserError("This command only works in a server.".into()))?;
        Ok(Self { ctx: ctx.serenity_context(), data: ctx.data(), guild_id, user: ctx.author().clone(), source: crate::changes::Source::Slash })
    }

    pub fn from_interaction(ctx: &'a serenity::Context, data: &'a Data, guild_id: GuildId, user: &User) -> Self {
        Self { ctx, data, guild_id, user: user.clone(), source: crate::changes::Source::Panel }
    }

    pub fn from_dashboard(ctx: &'a serenity::Context, data: &'a Data, guild_id: GuildId, user: &User) -> Self {
        Self { ctx, data, guild_id, user: user.clone(), source: crate::changes::Source::Dashboard }
    }

    /// Who is making a settings change, and from where.
    pub fn by(&self) -> crate::changes::ChangeBy {
        crate::changes::ChangeBy { user: self.user.id.get() as i64, source: self.source }
    }
}
