-- Utility part 3: server time and quiet hours, auto messages, reminders, birthdays, polls.
CREATE TABLE schedule_settings (
    guild_id BIGINT PRIMARY KEY,
    utc_offset_mins INTEGER NOT NULL DEFAULT 0,
    quiet_enabled BOOLEAN NOT NULL DEFAULT false,
    quiet_start INTEGER NOT NULL DEFAULT 1380,
    quiet_end INTEGER NOT NULL DEFAULT 480,
    birthday_enabled BOOLEAN NOT NULL DEFAULT false,
    birthday_channel BIGINT,
    birthday_role BIGINT,
    birthday_hour INTEGER NOT NULL DEFAULT 9,
    birthday_text TEXT NOT NULL DEFAULT '🎂 Happy birthday {mention}!'
);

CREATE TABLE auto_messages (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    channel_id BIGINT NOT NULL,
    text TEXT NOT NULL,
    embed BOOLEAN NOT NULL DEFAULT false,
    title TEXT NOT NULL DEFAULT '',
    every_mins INTEGER,
    daily_at INTEGER,
    delete_previous BOOLEAN NOT NULL DEFAULT false,
    quiet BOOLEAN NOT NULL DEFAULT true,
    enabled BOOLEAN NOT NULL DEFAULT true,
    next_run TIMESTAMPTZ NOT NULL,
    last_message_id BIGINT,
    UNIQUE (guild_id, name)
);

CREATE TABLE reminders (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    text TEXT NOT NULL,
    due_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    done BOOLEAN NOT NULL DEFAULT false
);
CREATE INDEX reminders_due ON reminders (due_at) WHERE NOT done;

CREATE TABLE birthdays (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    month SMALLINT NOT NULL,
    day SMALLINT NOT NULL,
    announced_year INTEGER,
    role_given_on DATE,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE polls (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT,
    question TEXT NOT NULL,
    options TEXT[] NOT NULL,
    kind TEXT NOT NULL DEFAULT 'single',
    anonymous BOOLEAN NOT NULL DEFAULT false,
    ends_at TIMESTAMPTZ,
    ended BOOLEAN NOT NULL DEFAULT false,
    created_by BIGINT NOT NULL
);

CREATE TABLE poll_votes (
    poll_id BIGINT NOT NULL REFERENCES polls (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    choices INTEGER[] NOT NULL,
    PRIMARY KEY (poll_id, user_id)
);
