-- What happened on the website and in a connection, in order: which button, which message, what came of it (ADR 0089).
-- Never what was typed, shown, copied or sent. Kept for 14 days (retention.ts), at most 20000 rows a day per account.
CREATE TABLE IF NOT EXISTS event_log (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  visit text NOT NULL,
  at timestamptz NOT NULL,
  name text NOT NULL,
  detail text NOT NULL,
  times integer NOT NULL
);
CREATE INDEX IF NOT EXISTS event_log_account ON event_log(account_id,at);
CREATE INDEX IF NOT EXISTS event_log_at ON event_log(at);
