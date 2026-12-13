-- Engagement part 1: announcements, questions, introductions, starboard, mail list, boost messages.
CREATE TABLE engage_settings (
    guild_id BIGINT PRIMARY KEY,
    announce_channels BIGINT[] NOT NULL DEFAULT '{}',
    qotd_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    qotd_channel BIGINT,
    qotd_hour INTEGER NOT NULL DEFAULT 9,
    qotd_role BIGINT,
    qotd_thread BOOLEAN NOT NULL DEFAULT FALSE,
    qotd_last TEXT NOT NULL DEFAULT '',
    qotw_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    qotw_channel BIGINT,
    qotw_day INTEGER NOT NULL DEFAULT 0,
    qotw_hour INTEGER NOT NULL DEFAULT 10,
    qotw_role BIGINT,
    qotw_thread BOOLEAN NOT NULL DEFAULT FALSE,
    qotw_last TEXT NOT NULL DEFAULT '',
    intro_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    intro_channel BIGINT,
    intro_prompts TEXT NOT NULL DEFAULT 'Name or nickname' || E'\n' || 'Where are you from?' || E'\n' || 'What are you into?',
    intro_role BIGINT,
    star_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    star_channel BIGINT,
    star_threshold INTEGER NOT NULL DEFAULT 3,
    star_emoji TEXT NOT NULL DEFAULT '⭐',
    mail_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    mail_channel BIGINT,
    boost_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    boost_channel BIGINT,
    boost_text TEXT NOT NULL DEFAULT 'Thank you {user} for boosting {server}! We''re at {count} boosts.'
);

CREATE TABLE questions (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('daily', 'weekly')),
    text TEXT NOT NULL,
    used BOOLEAN NOT NULL DEFAULT FALSE,
    created_by BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX questions_pick ON questions (guild_id, kind, used);

CREATE TABLE intros (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE star_posts (
    guild_id BIGINT NOT NULL,
    source_message_id BIGINT PRIMARY KEY,
    source_channel_id BIGINT NOT NULL,
    author_id BIGINT NOT NULL,
    star_message_id BIGINT,
    stars INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE mail_subs (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);
