-- Team places saved for an address that has no confirmed account yet. Adding such an address answers the same as
-- adding an account, so the team page does not tell an owner which addresses have accounts. The place becomes a
-- membership when that address signs in to a confirmed account.
CREATE TABLE IF NOT EXISTS team_invites (
  id uuid PRIMARY KEY,
  owner_account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  email text NOT NULL CHECK (char_length(email) BETWEEN 3 AND 254),
  role text NOT NULL CHECK (role IN ('viewer','technician')),
  group_name text CHECK (group_name IS NULL OR char_length(group_name) BETWEEN 1 AND 40),
  tools text[] CHECK (tools <@ ARRAY['files','audio','recording','drive','print','clipboard','ui_tree']),
  may_restart boolean NOT NULL DEFAULT false,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS team_invites_owner_email ON team_invites(owner_account_id, lower(email));
CREATE INDEX IF NOT EXISTS team_invites_email ON team_invites(lower(email));
