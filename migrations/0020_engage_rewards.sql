-- Engagement part 2: levels, milestone roles, points, reputation, badges, event rewards and spotlight.
CREATE TABLE rewards_settings (
    guild_id BIGINT PRIMARY KEY,
    xp_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    xp_min INTEGER NOT NULL DEFAULT 15,
    xp_max INTEGER NOT NULL DEFAULT 25,
    xp_cooldown INTEGER NOT NULL DEFAULT 60,
    levelup_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    levelup_channel BIGINT,
    levelup_text TEXT NOT NULL DEFAULT 'GG {user}, you reached level {level}!',
    replace_roles BOOLEAN NOT NULL DEFAULT FALSE,
    ignored_channels BIGINT[] NOT NULL DEFAULT '{}',
    rep_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    rep_cooldown_hours INTEGER NOT NULL DEFAULT 24,
    spotlight_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    spotlight_channel BIGINT,
    spotlight_days INTEGER NOT NULL DEFAULT 7,
    spotlight_metric TEXT NOT NULL DEFAULT 'xp' CHECK (spotlight_metric IN ('xp', 'points')),
    spotlight_hour INTEGER NOT NULL DEFAULT 12,
    spotlight_last TEXT NOT NULL DEFAULT '',
    spotlight_winner BIGINT
);

CREATE TABLE member_stats (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    xp BIGINT NOT NULL DEFAULT 0,
    level INTEGER NOT NULL DEFAULT 0,
    messages BIGINT NOT NULL DEFAULT 0,
    period_xp BIGINT NOT NULL DEFAULT 0,
    bio TEXT NOT NULL DEFAULT '',
    colour INTEGER,
    PRIMARY KEY (guild_id, user_id)
);
CREATE INDEX member_stats_xp ON member_stats (guild_id, xp DESC);

CREATE TABLE level_roles (
    guild_id BIGINT NOT NULL,
    level INTEGER NOT NULL,
    role_id BIGINT NOT NULL,
    PRIMARY KEY (guild_id, level)
);

CREATE TABLE points (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    balance BIGINT NOT NULL DEFAULT 0 CHECK (balance >= 0),
    period_earned BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, user_id)
);
CREATE INDEX points_balance ON points (guild_id, balance DESC);

CREATE TABLE point_log (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    delta BIGINT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    by_user BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX point_log_user ON point_log (guild_id, user_id, id DESC);

CREATE TABLE reps (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    giver_id BIGINT NOT NULL,
    receiver_id BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX reps_giver ON reps (guild_id, giver_id, created_at DESC);
CREATE INDEX reps_receiver ON reps (guild_id, receiver_id);

CREATE TABLE badges (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    emoji TEXT NOT NULL,
    UNIQUE (guild_id, name)
);

CREATE TABLE member_badges (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    badge_id BIGINT NOT NULL REFERENCES badges (id) ON DELETE CASCADE,
    PRIMARY KEY (guild_id, user_id, badge_id)
);

CREATE TABLE reward_events (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    points BIGINT NOT NULL,
    xp BIGINT NOT NULL DEFAULT 0,
    channel_id BIGINT NOT NULL,
    message_id BIGINT,
    voice_channel BIGINT,
    ends_at TIMESTAMPTZ NOT NULL,
    ended BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE event_checkins (
    event_id BIGINT NOT NULL REFERENCES reward_events (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (event_id, user_id)
);
