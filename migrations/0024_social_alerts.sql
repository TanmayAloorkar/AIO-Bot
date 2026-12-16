-- Social alerts: feeds polled for new posts, Twitch live state, bundling and per-platform templates.
CREATE TABLE alert_settings (
    guild_id BIGINT PRIMARY KEY,
    bundle BOOLEAN NOT NULL DEFAULT TRUE,
    recaps BOOLEAN NOT NULL DEFAULT TRUE,
    clips_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    clips_channel BIGINT
);

CREATE TABLE alert_feeds (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    platform TEXT NOT NULL,
    account TEXT NOT NULL,
    url TEXT NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    channel_id BIGINT NOT NULL,
    role_id BIGINT,
    kinds TEXT NOT NULL DEFAULT '',
    include_words TEXT NOT NULL DEFAULT '',
    exclude_words TEXT NOT NULL DEFAULT '',
    template TEXT NOT NULL DEFAULT '',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    primed BOOLEAN NOT NULL DEFAULT FALSE,
    next_check TIMESTAMPTZ NOT NULL DEFAULT now(),
    fails INTEGER NOT NULL DEFAULT 0,
    last_error TEXT NOT NULL DEFAULT '',
    last_ok TIMESTAMPTZ,
    page_hash TEXT NOT NULL DEFAULT '',
    live_since TIMESTAMPTZ,
    live_game TEXT NOT NULL DEFAULT '',
    live_title TEXT NOT NULL DEFAULT '',
    live_misses INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX alert_feeds_due ON alert_feeds (next_check) WHERE enabled;

CREATE TABLE alert_seen (
    feed_id BIGINT NOT NULL REFERENCES alert_feeds (id) ON DELETE CASCADE,
    item_key TEXT NOT NULL,
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (feed_id, item_key)
);

CREATE TABLE alert_posts (
    guild_id BIGINT NOT NULL,
    link_key TEXT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT NOT NULL,
    platforms TEXT NOT NULL,
    posted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (guild_id, link_key)
);

CREATE TABLE alert_templates (
    guild_id BIGINT NOT NULL,
    platform TEXT NOT NULL,
    template TEXT NOT NULL,
    PRIMARY KEY (guild_id, platform)
);
