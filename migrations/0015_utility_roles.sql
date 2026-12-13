-- Utility part 2: role menus, responses (custom commands, auto respond, tags), sticky notes.
CREATE TABLE role_menus (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'buttons',
    mode TEXT NOT NULL DEFAULT 'any',
    channel_id BIGINT,
    message_id BIGINT,
    title TEXT NOT NULL DEFAULT '',
    text TEXT NOT NULL DEFAULT '',
    UNIQUE (guild_id, name)
);

CREATE TABLE role_menu_roles (
    menu_id BIGINT NOT NULL REFERENCES role_menus (id) ON DELETE CASCADE,
    role_id BIGINT NOT NULL,
    emoji TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (menu_id, role_id)
);

CREATE TABLE responses (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    kind TEXT NOT NULL,
    trigger TEXT NOT NULL,
    matching TEXT NOT NULL DEFAULT 'contains',
    text TEXT NOT NULL,
    embed BOOLEAN NOT NULL DEFAULT false,
    title TEXT NOT NULL DEFAULT '',
    colour INTEGER NOT NULL DEFAULT 12231679,
    reply BOOLEAN NOT NULL DEFAULT true,
    delete_trigger BOOLEAN NOT NULL DEFAULT false,
    cooldown_secs INTEGER NOT NULL DEFAULT 5,
    channels BIGINT[] NOT NULL DEFAULT '{}',
    roles BIGINT[] NOT NULL DEFAULT '{}',
    enabled BOOLEAN NOT NULL DEFAULT true,
    uses BIGINT NOT NULL DEFAULT 0,
    UNIQUE (guild_id, kind, trigger)
);

CREATE TABLE response_settings (
    guild_id BIGINT PRIMARY KEY,
    prefix TEXT NOT NULL DEFAULT '!'
);

CREATE TABLE stickies (
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    text TEXT NOT NULL,
    embed BOOLEAN NOT NULL DEFAULT false,
    title TEXT NOT NULL DEFAULT '',
    colour INTEGER NOT NULL DEFAULT 12231679,
    message_id BIGINT,
    PRIMARY KEY (guild_id, channel_id)
);
