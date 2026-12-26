CREATE TABLE IF NOT EXISTS view_sessions (
  id uuid PRIMARY KEY,
  account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  source text NOT NULL CHECK (source IN ('desktop','synthetic')),
  token_hash text NOT NULL,
  expires_at timestamptz NOT NULL,
  status text NOT NULL CHECK (status IN ('requested','connecting','active','ended','denied')),
  created_at timestamptz NOT NULL DEFAULT now()
);
-- Migrations run again on every release. Migration 034 lets several people connect, so this rule must not come back.
DO $$ BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM information_schema.columns
    WHERE table_schema=current_schema() AND table_name='machines' AND column_name='viewer_limit'
  ) THEN
    CREATE UNIQUE INDEX IF NOT EXISTS view_sessions_one_live_machine
    ON view_sessions(machine_id) WHERE status IN ('requested','connecting','active');
  END IF;
END $$;
