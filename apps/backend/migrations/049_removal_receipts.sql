ALTER TABLE machines ADD COLUMN IF NOT EXISTS removal_stage text
  CHECK (removal_stage IN ('incomplete', 'finalizing', 'verified'));
ALTER TABLE machines ADD COLUMN IF NOT EXISTS removal_challenge uuid;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS removal_deadline timestamptz;
