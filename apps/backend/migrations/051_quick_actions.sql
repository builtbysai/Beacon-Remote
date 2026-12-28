-- Lock, sleep and sign out travel like a restart (ADR 0102).
ALTER TABLE machine_restarts ADD COLUMN IF NOT EXISTS action text NOT NULL DEFAULT 'restart'
  CHECK (action IN ('restart','lock','sleep','signout'));
