-- Sign-in with a passkey, Google or an emailed link; the password is a fallback (ADR 0075).
-- An account without a password has password_hash '!', which no password matches (guests already use it).
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS google_subject text;
CREATE UNIQUE INDEX IF NOT EXISTS accounts_google_subject ON accounts(google_subject) WHERE google_subject IS NOT NULL;
-- When this browser proved who it is: adding a sign-in method, or deleting an account without a password, needs a
-- recent one.
ALTER TABLE browser_sessions ADD COLUMN IF NOT EXISTS authenticated_at timestamptz NOT NULL DEFAULT now();
CREATE TABLE IF NOT EXISTS passkeys (
  id text PRIMARY KEY,
  account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  public_key bytea NOT NULL,
  counter bigint NOT NULL DEFAULT 0,
  transports text[] NOT NULL DEFAULT '{}',
  name text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  last_used_at timestamptz
);
CREATE INDEX IF NOT EXISTS passkeys_account ON passkeys(account_id);
-- Emailed sign-in links. Only a hash of each token is kept; the address may not have an account yet.
CREATE TABLE IF NOT EXISTS signin_links (
  token_hash text PRIMARY KEY,
  email text NOT NULL,
  expires_at timestamptz NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS signin_links_email ON signin_links(email);
