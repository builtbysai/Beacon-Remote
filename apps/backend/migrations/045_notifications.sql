-- The bell on the website (ADR 0090): account_notices is the list, this is how far its owner has looked. What was there
-- before the bell counts as seen.
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS notices_seen_at timestamptz NOT NULL DEFAULT now();
-- "Tell me when a computer goes offline or comes back": off until asked for.
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS notify_status boolean NOT NULL DEFAULT false;
-- Whether that was last said about this computer, so each change is said once.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS reported_offline boolean NOT NULL DEFAULT false;
