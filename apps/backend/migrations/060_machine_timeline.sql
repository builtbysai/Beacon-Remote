-- When a computer was there, asleep, off or silent (ADR 0117): changes only, for a week, seen by its owner alone.
CREATE TABLE IF NOT EXISTS machine_timeline (
  id bigserial PRIMARY KEY,
  machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  -- online: its app answers. windows: running, nobody signed in or locked. app: signed in, the app is missing.
  -- asleep, off: its own last word. silent: nothing heard, and no last word.
  state text NOT NULL CHECK (state IN ('online','windows','app','asleep','off','silent')),
  at timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS machine_timeline_machine ON machine_timeline(machine_id,id DESC);
-- Since when the status service says the same, so that a desktop that is just starting is not called one without the app.
ALTER TABLE boot_agents ADD COLUMN IF NOT EXISTS state_since timestamptz;
