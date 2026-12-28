-- A removed computer its owner cleared from the list. The row stays: its activity, and a removal the computer has not
-- confirmed yet, still need it. A computer paired again is shown whatever this says.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS cleared_at timestamptz;
