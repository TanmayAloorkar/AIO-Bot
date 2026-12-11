//! Staff status: who to ping.
use super::logic::{ping_targets, Audience, Ping};
use super::store;
use crate::{settings, Data, Error};
use poise::serenity_prelude::{self as serenity, CreateAllowedMentions, GuildId, RoleId, UserId};

/// Ping content and allowed mentions limited to exactly those targets (spec §7.3). Empty on failure, logged.
pub async fn ping(ctx: &serenity::Context, data: &Data, gid: GuildId, audience: Audience) -> (String, CreateAllowedMentions) {
    match targets(ctx, data, gid, audience).await {
        Ok(p) => render(&p),
        Err(e) => {
            tracing::error!("staff ping lookup failed: {e:?}");
            (String::new(), CreateAllowedMentions::new())
        }
    }
}

/// Re-renders the status board. Task 9 implements it; standby calls it on start, extend and end.
pub async fn refresh_board(_ctx: &serenity::Context, _data: &Data, _gid: GuildId) {}

async fn targets(ctx: &serenity::Context, data: &Data, gid: GuildId, audience: Audience) -> Result<Ping, Error> {
    let g = gid.get() as i64;
    let ss = store::get_settings(&data.db, g).await?;
    let gs = settings::get_or_create(&data.db, g).await?;
    let ids = store::available_staff(&data.db, g).await?;
    // Roles come from the member cache; a member missing from it counts as holding no roles.
    let available: Vec<(i64, Vec<i64>)> = {
        let guild = ctx.cache.guild(gid);
        ids.iter()
            .map(|&u| {
                let roles = guild.as_ref().and_then(|g| g.members.get(&UserId::new(u as u64))).map(|m| m.roles.iter().map(|r| r.get() as i64).collect()).unwrap_or_default();
                (u, roles)
            })
            .collect()
    };
    Ok(ping_targets(&available, audience, &ss, &gs))
}

fn render(p: &Ping) -> (String, CreateAllowedMentions) {
    match p {
        Ping::Users(u) => (
            u.iter().map(|u| format!("<@{u}>")).collect::<Vec<_>>().join(" "),
            CreateAllowedMentions::new().users(u.iter().map(|u| UserId::new(*u as u64))),
        ),
        Ping::Roles(r) => (
            r.iter().map(|r| format!("<@&{r}>")).collect::<Vec<_>>().join(" "),
            CreateAllowedMentions::new().roles(r.iter().map(|r| RoleId::new(*r as u64))),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_limits_mentions() {
        let (c, m) = render(&Ping::Users(vec![5, 6]));
        assert_eq!(c, "<@5> <@6>");
        let v = serde_json::to_value(m).unwrap();
        assert_eq!(v["users"], serde_json::json!(["5", "6"]));
        assert!(v["roles"].as_array().is_none_or(|r| r.is_empty()));
        let (c, m) = render(&Ping::Roles(vec![9]));
        assert_eq!(c, "<@&9>");
        assert_eq!(serde_json::to_value(m).unwrap()["roles"], serde_json::json!(["9"]));
        assert_eq!(render(&Ping::Roles(vec![])).0, "");
    }
}
