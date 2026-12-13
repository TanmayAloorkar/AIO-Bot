-- Utility part 1 (Members): welcome, goodbye, auto roles, member-count channels.
CREATE TABLE member_settings (
    guild_id BIGINT PRIMARY KEY,
    welcome_enabled BOOLEAN NOT NULL DEFAULT false,
    welcome_channel BIGINT,
    welcome_embed BOOLEAN NOT NULL DEFAULT true,
    welcome_title TEXT NOT NULL DEFAULT 'Welcome to {server}, {user}!',
    welcome_text TEXT NOT NULL DEFAULT '{mention}, you''re member #{count}. Say hi!',
    welcome_colour INTEGER NOT NULL DEFAULT 12231679,
    welcome_image TEXT NOT NULL DEFAULT '',
    welcome_button_label TEXT NOT NULL DEFAULT '',
    welcome_button_url TEXT NOT NULL DEFAULT '',
    welcome_dm BOOLEAN NOT NULL DEFAULT false,
    goodbye_enabled BOOLEAN NOT NULL DEFAULT false,
    goodbye_channel BIGINT,
    goodbye_embed BOOLEAN NOT NULL DEFAULT false,
    goodbye_text TEXT NOT NULL DEFAULT '{user} left. We''re now {count}.',
    autoroles_humans BIGINT[] NOT NULL DEFAULT '{}',
    autoroles_bots BIGINT[] NOT NULL DEFAULT '{}',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE member_counters (
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    kind TEXT NOT NULL,
    template TEXT NOT NULL,
    PRIMARY KEY (guild_id, channel_id)
);

CREATE INDEX protection_invites_inviter ON protection_invites (guild_id, inviter_id);
