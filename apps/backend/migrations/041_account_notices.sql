-- What the account's owner was emailed about, so "This wasn't me" can open that exact change after signing in. The id in
-- the email opens nothing by itself. Kept for a year (retention.ts).
CREATE TABLE IF NOT EXISTS account_notices (
  id uuid PRIMARY KEY,
  account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  kind text NOT NULL,
  detail text[] NOT NULL DEFAULT '{}',
  browser text,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS account_notices_account ON account_notices(account_id,created_at);
-- Emails that are not about the safety of the account can be switched off.
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS optional_mail boolean NOT NULL DEFAULT true;
-- Which browser a session belongs to ("Chrome on Windows") and its time zone, for the list in Settings and for emails.
ALTER TABLE browser_sessions ADD COLUMN IF NOT EXISTS browser text;
ALTER TABLE browser_sessions ADD COLUMN IF NOT EXISTS time_zone text;
