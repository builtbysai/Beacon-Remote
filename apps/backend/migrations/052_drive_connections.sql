-- Saving to the person's own Google Drive (ADR 0099): Google's permission, encrypted under a key from SESSION_SECRET. It
-- reaches only files this app made there. Gone with the account, and with Disconnect.
CREATE TABLE IF NOT EXISTS drive_connections (
  account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  refresh_token bytea NOT NULL,
  connected_at timestamptz NOT NULL DEFAULT now()
);
