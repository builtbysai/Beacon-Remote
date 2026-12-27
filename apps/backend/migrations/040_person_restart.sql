-- Whether the owner lets this person restart the computer while they control it (ADR 0083). Off unless chosen.
ALTER TABLE support_relationships ADD COLUMN IF NOT EXISTS may_restart boolean NOT NULL DEFAULT false;
ALTER TABLE team_members ADD COLUMN IF NOT EXISTS may_restart boolean NOT NULL DEFAULT false;
-- Set when someone other than the owner asked, so that the computer can say so.
ALTER TABLE machine_restarts ADD COLUMN IF NOT EXISTS by_helper boolean NOT NULL DEFAULT false;
