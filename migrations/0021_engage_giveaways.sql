-- Engagement part 3: giveaways.
CREATE TABLE giveaway_settings (
    guild_id BIGINT PRIMARY KEY,
    manager_role BIGINT,
    default_channel BIGINT,
    dm_winners BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE TABLE giveaways (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT,
    prize TEXT NOT NULL,
    winners_count INTEGER NOT NULL,
    host_id BIGINT NOT NULL,
    start_at TIMESTAMPTZ NOT NULL,
    duration_secs BIGINT NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL,
    status TEXT NOT NULL DEFAULT 'scheduled' CHECK (status IN ('scheduled', 'running', 'ended', 'cancelled')),
    req_role BIGINT,
    req_level INTEGER NOT NULL DEFAULT 0,
    req_points BIGINT NOT NULL DEFAULT 0,
    req_days INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX giveaways_guild ON giveaways (guild_id, id DESC);
CREATE INDEX giveaways_due ON giveaways (status, start_at, ends_at);

CREATE TABLE giveaway_entries (
    giveaway_id BIGINT NOT NULL REFERENCES giveaways (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (giveaway_id, user_id)
);

CREATE TABLE giveaway_winners (
    giveaway_id BIGINT NOT NULL REFERENCES giveaways (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (giveaway_id, user_id)
);
