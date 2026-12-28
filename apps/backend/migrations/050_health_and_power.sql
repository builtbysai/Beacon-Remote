-- How a computer is doing (ADR 0101), as it last said with its presence; and which of its drives are nearly full, so
-- that its owner is told once and not with every report.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS health jsonb;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS low_drives text[] NOT NULL DEFAULT '{}';
-- Lock, sleep and sign out travel like a restart (ADR 0102).
ALTER TABLE machine_restarts ADD COLUMN IF NOT EXISTS action text NOT NULL DEFAULT 'restart'
  CHECK (action IN ('restart','lock','sleep','signout'));
