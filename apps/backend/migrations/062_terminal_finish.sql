-- A terminal that finishes its work after a disconnect (ADR 0080, item 9), and staying reachable while plugged in
-- (ADR 0127). Both are off until the owner turns them on, and offered only where the computer said it can.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS terminal_finish boolean NOT NULL DEFAULT false;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS terminal_finish_ready boolean NOT NULL DEFAULT false;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS stay_reachable boolean NOT NULL DEFAULT false;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS stay_reachable_ready boolean NOT NULL DEFAULT false;
-- The terminal running alone right now, as the computer last said, and when the owner last asked for them to stop.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS terminal_linger_lease uuid;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS terminal_linger_until timestamptz;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS terminal_linger_seen_at timestamptz;
ALTER TABLE machines ADD COLUMN IF NOT EXISTS terminal_stop_at timestamptz;
