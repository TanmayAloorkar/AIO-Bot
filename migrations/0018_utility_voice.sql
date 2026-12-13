-- Utility part 5: temporary voice channels, voice links and server backups.
CREATE TABLE temp_creators (
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    template TEXT NOT NULL DEFAULT '{user}''s room',
    user_limit INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, channel_id)
);

CREATE TABLE temp_rooms (
    channel_id BIGINT PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    owner_id BIGINT NOT NULL,
    creator_id BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE voice_links (
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (guild_id, channel_id)
);

CREATE TABLE backups (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    created_by BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    roles_n INTEGER NOT NULL,
    categories_n INTEGER NOT NULL,
    channels_n INTEGER NOT NULL,
    data TEXT NOT NULL,
    UNIQUE (guild_id, name)
);
