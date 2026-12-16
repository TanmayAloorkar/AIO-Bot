-- Fun, part 1: counting, trivia (the other games keep no data).
CREATE TABLE fun_settings (
    guild_id BIGINT PRIMARY KEY,
    counting_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    counting_channel BIGINT,
    counting_every INTEGER NOT NULL DEFAULT 100,
    counting_double BOOLEAN NOT NULL DEFAULT FALSE,
    trivia_secs INTEGER NOT NULL DEFAULT 20,
    trivia_channel BIGINT
);

CREATE TABLE counting_state (
    guild_id BIGINT PRIMARY KEY,
    current BIGINT NOT NULL DEFAULT 0,
    last_user BIGINT,
    best BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE counting_scores (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    correct BIGINT NOT NULL DEFAULT 0,
    ruined INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE trivia_games (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT,
    category TEXT NOT NULL,
    difficulty TEXT NOT NULL,
    question TEXT NOT NULL,
    options TEXT[] NOT NULL,
    correct_idx INTEGER NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL,
    resolved BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE INDEX trivia_games_open ON trivia_games (ends_at) WHERE NOT resolved;

CREATE TABLE trivia_answers (
    game_id BIGINT NOT NULL REFERENCES trivia_games (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    choice INTEGER NOT NULL,
    PRIMARY KEY (game_id, user_id)
);

CREATE TABLE trivia_scores (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    points BIGINT NOT NULL DEFAULT 0,
    correct INTEGER NOT NULL DEFAULT 0,
    played INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, user_id)
);
