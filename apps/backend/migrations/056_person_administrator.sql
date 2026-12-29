-- Whether the owner lets this person see and answer Windows' administrator prompts on this computer (ADR 0097). Off unless
-- turned on for them, never part of a team role, and gone with the access it belongs to.
ALTER TABLE support_relationships ADD COLUMN IF NOT EXISTS may_admin boolean NOT NULL DEFAULT false;
-- The browsers of such people that were approved at the computer, as it last said.
ALTER TABLE signin_endpoints ADD COLUMN IF NOT EXISTS person_viewers text[] NOT NULL DEFAULT '{}';
