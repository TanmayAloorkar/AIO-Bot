-- The mail list no longer sends direct messages: staff posts in the mail channel ping these roles instead.
ALTER TABLE engage_settings ADD COLUMN mail_roles BIGINT[] NOT NULL DEFAULT '{}';
DROP TABLE mail_subs;
