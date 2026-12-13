-- Utility part 4: suggestions, forms, tickets, lists and AFK.
CREATE TABLE community_settings (
    guild_id BIGINT PRIMARY KEY,
    suggestions_enabled BOOLEAN NOT NULL DEFAULT true,
    suggestions_channel BIGINT,
    tickets_enabled BOOLEAN NOT NULL DEFAULT false,
    tickets_category BIGINT,
    tickets_log_channel BIGINT,
    tickets_staff_roles BIGINT[] NOT NULL DEFAULT '{}',
    tickets_max_open INTEGER NOT NULL DEFAULT 1,
    afk_enabled BOOLEAN NOT NULL DEFAULT true
);

CREATE TABLE suggestions (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    channel_id BIGINT NOT NULL,
    message_id BIGINT,
    user_id BIGINT NOT NULL,
    text TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open',
    reason TEXT NOT NULL DEFAULT '',
    decided_by BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX suggestions_user ON suggestions (guild_id, user_id);

CREATE TABLE suggestion_votes (
    suggestion_id BIGINT NOT NULL REFERENCES suggestions (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    vote SMALLINT NOT NULL,
    PRIMARY KEY (suggestion_id, user_id)
);

CREATE TABLE forms (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    title TEXT NOT NULL,
    questions TEXT[] NOT NULL,
    long_answer BOOLEAN[] NOT NULL,
    channel_id BIGINT NOT NULL,
    once BOOLEAN NOT NULL DEFAULT false,
    enabled BOOLEAN NOT NULL DEFAULT true,
    UNIQUE (guild_id, name)
);

CREATE TABLE form_responses (
    id BIGSERIAL PRIMARY KEY,
    form_id BIGINT NOT NULL REFERENCES forms (id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL,
    answers TEXT[] NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX form_responses_form ON form_responses (form_id, id);

CREATE TABLE community_tickets (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    channel_id BIGINT,
    subject TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open',
    closed_by BIGINT,
    close_reason TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at TIMESTAMPTZ
);
CREATE INDEX community_tickets_channel ON community_tickets (channel_id) WHERE channel_id IS NOT NULL;

CREATE TABLE member_lists (
    id BIGSERIAL PRIMARY KEY,
    guild_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    open BOOLEAN NOT NULL DEFAULT true,
    created_by BIGINT NOT NULL,
    UNIQUE (guild_id, name)
);

CREATE TABLE list_items (
    id BIGSERIAL PRIMARY KEY,
    list_id BIGINT NOT NULL REFERENCES member_lists (id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    done BOOLEAN NOT NULL DEFAULT false,
    added_by BIGINT NOT NULL
);

CREATE TABLE afk (
    guild_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    since TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (guild_id, user_id)
);
