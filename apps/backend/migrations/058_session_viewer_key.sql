-- The browser's own public key, passed on to the computer, which decides whether it knows it (ADR 0112).
ALTER TABLE view_sessions ADD COLUMN IF NOT EXISTS viewer_key text;
