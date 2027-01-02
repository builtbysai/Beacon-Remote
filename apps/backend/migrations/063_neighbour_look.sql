-- A neighbour that looks (ADR 0128): another of the owner's computers on the same network says whether a gone one still
-- answers there. Offered only where that computer's own user allowed it; each question is answered once and kept a day.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS looks_ready boolean NOT NULL DEFAULT false;
CREATE TABLE IF NOT EXISTS machine_looks (
  id uuid PRIMARY KEY,
  target_machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  via_machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  macs text[] NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  delivered_at timestamptz,
  answer text CHECK (answer IN ('answers','silent','unknown')),
  answered_at timestamptz
);
CREATE INDEX IF NOT EXISTS machine_looks_via ON machine_looks(via_machine_id) WHERE delivered_at IS NULL;
CREATE INDEX IF NOT EXISTS machine_looks_target ON machine_looks(target_machine_id, created_at DESC);
