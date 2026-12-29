-- A Windows prompt that waits on a computer (ADR 0103), so that its owner hears of it. Only what Windows says about the
-- program; the picture and the answer go over the owner's own connection.
CREATE TABLE IF NOT EXISTS computer_prompts (
  id uuid PRIMARY KEY,
  machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  program text NOT NULL CHECK (length(program)<=120),
  publisher text NOT NULL CHECK (length(publisher)<=120),
  opened_at timestamptz NOT NULL DEFAULT now(),
  -- The computer repeats it while the prompt is up; one it stopped repeating is gone.
  seen_at timestamptz NOT NULL DEFAULT now(),
  closed_at timestamptz
);
CREATE UNIQUE INDEX IF NOT EXISTS computer_prompts_open ON computer_prompts(machine_id) WHERE closed_at IS NULL;
ALTER TABLE phone_alerts ADD COLUMN IF NOT EXISTS prompts boolean NOT NULL DEFAULT false;
-- The prompts this phone shows now, and those it was last knocked for.
ALTER TABLE phone_alerts ADD COLUMN IF NOT EXISTS prompts_shown uuid[] NOT NULL DEFAULT '{}';
ALTER TABLE phone_alerts ADD COLUMN IF NOT EXISTS prompts_knocked uuid[] NOT NULL DEFAULT '{}';
