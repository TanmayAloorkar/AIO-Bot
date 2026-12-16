-- Fun, part 2: server currency, shop, daily rewards, slots and activity checks.
CREATE TABLE eco_settings (
    guild_id BIGINT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT 'coins',
    symbol TEXT NOT NULL DEFAULT '🪙',
    daily_amount INTEGER NOT NULL DEFAULT 100,
    daily_bonus INTEGER NOT NULL DEFAULT 10,
    daily_max_streak INTEGER NOT NULL DEFAULT 7,
    slots_max_bet INTEGER NOT NULL DEFAULT 500,
    trivia_per_point INTEGER NOT NULL DEFAULT 5,
    pay_enabled BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE TABLE eco_wallets (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    balance BIGINT NOT NULL DEFAULT 0 CHECK (balance >= 0),
    earned BIGINT NOT NULL DEFAULT 0,
    last_daily TIMESTAMPTZ,
    streak INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, user_id)
);
CREATE INDEX eco_wallets_top ON eco_wallets (guild_id, balance DESC);

CREATE TABLE eco_shop (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    price BIGINT NOT NULL CHECK (price > 0),
    role_id BIGINT,
    stock INTEGER CHECK (stock IS NULL OR stock >= 0),
    enabled BOOLEAN NOT NULL DEFAULT TRUE
);
CREATE UNIQUE INDEX eco_shop_name ON eco_shop (guild_id, lower(name));

CREATE TABLE eco_inventory (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    item_id BIGINT NOT NULL REFERENCES eco_shop (id) ON DELETE CASCADE,
    qty INTEGER NOT NULL CHECK (qty > 0),
    PRIMARY KEY (guild_id, user_id, item_id)
);

CREATE TABLE eco_checks (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT,
    reward INTEGER NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL,
    resolved BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE INDEX eco_checks_open ON eco_checks (ends_at) WHERE NOT resolved;

CREATE TABLE eco_check_claims (
    check_id BIGINT NOT NULL REFERENCES eco_checks (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (check_id, user_id)
);
