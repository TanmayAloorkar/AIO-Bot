-- Art of the Week: entries from the art channel and past winners.
CREATE TABLE art_settings (
    guild_id BIGINT PRIMARY KEY,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    art_channel BIGINT,
    showcase_channel BIGINT,
    day INTEGER NOT NULL DEFAULT 6,
    hour INTEGER NOT NULL DEFAULT 18,
    emoji TEXT NOT NULL DEFAULT '⭐',
    last_week TEXT NOT NULL DEFAULT ''
);

CREATE TABLE art_entries (
    message_id BIGINT PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    posted_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX art_entries_recent ON art_entries (guild_id, posted_at DESC);

CREATE TABLE art_winners (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT NOT NULL,
    votes INTEGER NOT NULL,
    picked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (guild_id, message_id)
);
