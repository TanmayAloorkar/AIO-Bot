-- Welcome embed: the member's avatar as a thumbnail and a footer line, like other bots' welcome cards.
ALTER TABLE member_settings ADD COLUMN welcome_thumbnail BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE member_settings ADD COLUMN welcome_footer TEXT NOT NULL DEFAULT '';
