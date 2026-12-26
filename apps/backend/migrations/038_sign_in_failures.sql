-- Wrong passwords for an account, counted so its owner can be told once in the activity log. No password, address or
-- place is kept.
CREATE TABLE IF NOT EXISTS sign_in_failures (
  account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  failures integer NOT NULL,
  since timestamptz NOT NULL,
  warned_at timestamptz
);
