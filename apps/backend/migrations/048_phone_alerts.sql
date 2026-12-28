-- Alerts on a phone (ADR 0094): what its account's owner chose for it on the website. No row, no alerts.
CREATE TABLE IF NOT EXISTS phone_alerts (
  machine_id uuid PRIMARY KEY REFERENCES machines(id) ON DELETE CASCADE,
  security boolean NOT NULL,
  devices boolean NOT NULL,
  people boolean NOT NULL,
  -- Whole hours in the owner's time zone; between them only security alerts go out, the rest waits.
  quiet_from smallint CHECK (quiet_from BETWEEN 0 AND 23),
  quiet_to smallint CHECK (quiet_to BETWEEN 0 AND 23),
  time_zone text NOT NULL DEFAULT 'UTC',
  -- Nothing from before the choice.
  since timestamptz NOT NULL DEFAULT now(),
  -- What the phone said it has shown, and what it was knocked for; at most the last day's.
  shown uuid[] NOT NULL DEFAULT '{}',
  knocked uuid[] NOT NULL DEFAULT '{}',
  CHECK ((quiet_from IS NULL)=(quiet_to IS NULL))
);
