-- A question of an ordinary program waits like one of Windows (ADR 0103), next to it.
ALTER TABLE computer_prompts ADD COLUMN IF NOT EXISTS kind text NOT NULL DEFAULT 'windows' CHECK (kind IN ('windows','program'));
DROP INDEX IF EXISTS computer_prompts_open;
CREATE UNIQUE INDEX IF NOT EXISTS computer_prompts_open_kind ON computer_prompts(machine_id,kind) WHERE closed_at IS NULL;
