-- Failures of the website, the server and the Windows programs, one row per kind of failure with a count (ADR 0085).
-- No account, computer or address is stored with one. Kept for 30 days after it last happened (retention.ts).
CREATE TABLE IF NOT EXISTS error_reports (
  fingerprint text PRIMARY KEY,
  source text NOT NULL,
  kind text NOT NULL,
  build text NOT NULL,
  message text NOT NULL,
  place text NOT NULL,
  times integer NOT NULL DEFAULT 1,
  first_at timestamptz NOT NULL DEFAULT now(),
  last_at timestamptz NOT NULL DEFAULT now()
);
