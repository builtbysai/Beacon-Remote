-- Whether the computer said that it takes connections from its own network only. The computer keeps the rule; this is shown.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS home_only boolean NOT NULL DEFAULT false;
