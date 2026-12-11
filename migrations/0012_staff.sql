CREATE TABLE staff_settings (
    guild_id BIGINT PRIMARY KEY,
    modmail_enabled BOOLEAN NOT NULL DEFAULT false,
    appeals_enabled BOOLEAN NOT NULL DEFAULT false,
    modmail_channel BIGINT,
    ticket_category BIGINT,
    staff_channel BIGINT,
    modmail_roles BIGINT[] NOT NULL DEFAULT '{}',
    substaff_roles BIGINT[] NOT NULL DEFAULT '{}',
    standby_role BIGINT,
    standby_commands TEXT[] NOT NULL DEFAULT '{warn,timeout,purge,voice_mute,voice_disconnect}',
    standby_max_mins INT NOT NULL DEFAULT 180,
    appeal_cooldown_days INT NOT NULL DEFAULT 7,
    board_message BIGINT,
    presence_ok BOOLEAN NOT NULL DEFAULT true
);

CREATE TABLE ticket_counters (guild_id BIGINT PRIMARY KEY, next INT NOT NULL);

CREATE TABLE tickets (
    guild_id BIGINT NOT NULL,
    number INT NOT NULL,
    member_id BIGINT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('ticket','appeal')),
    case_number INT,
    status TEXT NOT NULL CHECK (status IN ('waiting','open','closed','accepted','denied')),
    opened_by BIGINT,
    closed_by BIGINT,
    channel_id BIGINT,
    card_channel BIGINT,
    card_message BIGINT,
    sticky_message BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at TIMESTAMPTZ,
    preserved BOOLEAN NOT NULL DEFAULT false,
    purge_at TIMESTAMPTZ,
    PRIMARY KEY (guild_id, number)
);
CREATE UNIQUE INDEX tickets_one_open ON tickets (guild_id, member_id) WHERE kind = 'ticket' AND status IN ('waiting','open');
CREATE UNIQUE INDEX tickets_one_appeal ON tickets (guild_id, case_number) WHERE kind = 'appeal' AND status IN ('waiting','open');
CREATE INDEX tickets_channel ON tickets (channel_id) WHERE channel_id IS NOT NULL;
CREATE INDEX tickets_purge ON tickets (purge_at) WHERE purge_at IS NOT NULL;

CREATE TABLE ticket_messages (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    number INT NOT NULL,
    author_id BIGINT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('member','reply','anon_reply','internal')),
    content TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (guild_id, number) REFERENCES tickets (guild_id, number) ON DELETE CASCADE
);
CREATE INDEX ticket_messages_ticket ON ticket_messages (guild_id, number, id);

CREATE TABLE ticket_files (
    id BIGSERIAL PRIMARY KEY,
    message_id BIGINT NOT NULL REFERENCES ticket_messages (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    size BIGINT NOT NULL,
    content_type TEXT,
    dm_channel BIGINT,
    dm_message BIGINT,
    attachment_id BIGINT
);
CREATE INDEX ticket_files_message ON ticket_files (message_id);

CREATE TABLE transcript_menus (
    guild_id BIGINT NOT NULL,
    number INT NOT NULL,
    user_id BIGINT NOT NULL,
    dm_channel BIGINT NOT NULL,
    dm_message BIGINT NOT NULL,
    PRIMARY KEY (guild_id, number, user_id)
);

CREATE TABLE modmail_blocks (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    notified BOOLEAN NOT NULL DEFAULT false,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE snippets (
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (guild_id, name)
);

CREATE TABLE appeal_denials (
    guild_id BIGINT NOT NULL,
    case_number INT NOT NULL,
    denied_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (guild_id, case_number)
);

CREATE TABLE staff_status (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('available','busy','unavailable')),
    note TEXT,
    offline_since TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE standby_sessions (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    reason TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ends_at TIMESTAMPTZ NOT NULL,
    ended_at TIMESTAMPTZ,
    ended_how TEXT,
    announce_channel BIGINT,
    announce_message BIGINT,
    role_id BIGINT
);
CREATE UNIQUE INDEX standby_one_active ON standby_sessions (guild_id, user_id) WHERE ended_at IS NULL;

CREATE TABLE standby_blocks (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE handoff_counters (guild_id BIGINT PRIMARY KEY, next INT NOT NULL);

CREATE TABLE handoff_notes (
    guild_id BIGINT NOT NULL,
    id INT NOT NULL,
    text TEXT NOT NULL,
    author_id BIGINT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_by BIGINT,
    resolved_at TIMESTAMPTZ,
    PRIMARY KEY (guild_id, id)
);

ALTER TABLE cases ADD COLUMN via_standby BOOLEAN NOT NULL DEFAULT false;
