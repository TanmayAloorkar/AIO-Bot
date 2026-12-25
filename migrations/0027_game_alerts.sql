-- Fun, part 3: free-game and promotion alerts (from GamerPower).
CREATE TABLE game_alert_settings (
    guild_id BIGINT PRIMARY KEY,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    channel BIGINT,
    ping_role BIGINT,
    platforms TEXT NOT NULL DEFAULT '',
    kinds TEXT NOT NULL DEFAULT 'game',
    primed BOOLEAN NOT NULL DEFAULT FALSE,
    next_check TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error TEXT
);

CREATE TABLE game_alert_seen (
    guild_id BIGINT NOT NULL,
    deal_id BIGINT NOT NULL,
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (guild_id, deal_id)
);
