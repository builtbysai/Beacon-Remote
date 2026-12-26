-- ADR 0078: each browser has its own key, and the computer itself keeps the list of those it lets in. The server only carries
-- approvals, which it cannot sign, and removals, which only lower access. Public keys and signatures; no secret.
CREATE TABLE IF NOT EXISTS viewer_browsers (
  id uuid PRIMARY KEY,
  account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  viewer_key text NOT NULL,
  label text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  last_used_at timestamptz NOT NULL DEFAULT now(),
  removed_at timestamptz,
  UNIQUE (account_id, viewer_key)
);
CREATE TABLE IF NOT EXISTS viewer_approvals (
  machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  -- The sign-in service the approval names; one for a service replaced since counts for nothing.
  endpoint_key text NOT NULL,
  viewer_key text NOT NULL,
  approver_key text NOT NULL,
  issued_at_ms bigint NOT NULL,
  signature text NOT NULL,
  PRIMARY KEY (machine_id, endpoint_key, viewer_key)
);
ALTER TABLE browser_sessions ADD COLUMN IF NOT EXISTS viewer_key text;
-- What the computer last said it allows, for showing only: it decides by its own list.
ALTER TABLE signin_endpoints ADD COLUMN IF NOT EXISTS approved_viewers text[];
