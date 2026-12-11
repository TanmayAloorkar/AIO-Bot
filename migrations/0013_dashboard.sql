-- Web dashboard foundation: change log, per-command access, dashboard access and sessions, AutoMod hit counts.
CREATE TABLE settings_changes (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id BIGINT NOT NULL,
    area TEXT NOT NULL,
    key TEXT NOT NULL,
    old_value TEXT NOT NULL,
    new_value TEXT NOT NULL,
    source TEXT NOT NULL
);
CREATE INDEX settings_changes_guild ON settings_changes (guild_id, id DESC);

CREATE TABLE command_overrides (
    guild_id BIGINT NOT NULL,
    command TEXT NOT NULL,
    roles BIGINT[] NOT NULL DEFAULT '{}',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (guild_id, command)
);

CREATE TABLE dashboard_roles (
    guild_id BIGINT PRIMARY KEY,
    roles BIGINT[] NOT NULL DEFAULT '{}',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE dashboard_sessions (
    id TEXT PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    csrf TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX dashboard_sessions_user ON dashboard_sessions (guild_id, user_id);

CREATE TABLE oauth_states (
    state TEXT PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE automod_hits (
    guild_id BIGINT NOT NULL,
    day DATE NOT NULL,
    kind TEXT NOT NULL,
    hits INT NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, day, kind)
);

ALTER TABLE guild_settings ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
ALTER TABLE safety_settings ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
ALTER TABLE protection_settings ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
ALTER TABLE staff_settings ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
ALTER TABLE automod_rules ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
