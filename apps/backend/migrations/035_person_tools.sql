-- What each person may use on a shared computer (ADR 0077). NULL means no limit; an empty list means the screen only.
ALTER TABLE support_relationships ADD COLUMN IF NOT EXISTS tools text[]
  CHECK (tools <@ ARRAY['files','audio','recording','drive','print','clipboard','ui_tree']);
ALTER TABLE team_members ADD COLUMN IF NOT EXISTS tools text[]
  CHECK (tools <@ ARRAY['files','audio','recording','drive','print','clipboard','ui_tree']);
-- The limit a connection was opened with.
ALTER TABLE view_sessions ADD COLUMN IF NOT EXISTS tools text[];
-- Whether the computer said it enforces the limit. One that does not is never given a limited connection.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS person_tools boolean NOT NULL DEFAULT false;
