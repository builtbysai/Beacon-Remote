-- What the Sessions page shows (ADR 0093). A sign-in lease is authority and goes with the browser's sign-in; the record that
-- somebody was connected stays with the account.
CREATE TABLE IF NOT EXISTS connections (
  id uuid PRIMARY KEY,
  lease_id uuid NOT NULL,
  machine_id uuid NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
  account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  created_at timestamptz NOT NULL DEFAULT now(),
  ended_at timestamptz
);
CREATE INDEX IF NOT EXISTS connections_account ON connections(account_id,created_at DESC);
CREATE INDEX IF NOT EXISTS connections_lease ON connections(lease_id);

-- Kept by the database, so no way a lease ends can be missed.
CREATE OR REPLACE FUNCTION record_connection() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP='INSERT' THEN
    -- A reconnect within half a minute continues the same connection.
    UPDATE connections SET lease_id=NEW.id,ended_at=NULL WHERE id=(
      SELECT id FROM connections WHERE machine_id=NEW.machine_id AND account_id=NEW.account_id
        AND ended_at>now()-interval '30 seconds' ORDER BY ended_at DESC LIMIT 1);
    IF NOT FOUND THEN
      INSERT INTO connections(id,lease_id,machine_id,account_id,created_at)
        VALUES (NEW.id,NEW.id,NEW.machine_id,NEW.account_id,NEW.created_at);
    END IF;
  ELSIF TG_OP='UPDATE' THEN
    UPDATE connections SET ended_at=LEAST(NEW.ended_at,NEW.expires_at) WHERE lease_id=NEW.id AND ended_at IS NULL;
  ELSE
    UPDATE connections SET ended_at=LEAST(now(),OLD.expires_at) WHERE lease_id=OLD.id AND ended_at IS NULL;
  END IF;
  RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS connection_started ON signin_leases;
CREATE TRIGGER connection_started AFTER INSERT ON signin_leases FOR EACH ROW EXECUTE FUNCTION record_connection();
DROP TRIGGER IF EXISTS connection_ended ON signin_leases;
CREATE TRIGGER connection_ended AFTER UPDATE OF ended_at ON signin_leases FOR EACH ROW
  WHEN (OLD.ended_at IS NULL AND NEW.ended_at IS NOT NULL) EXECUTE FUNCTION record_connection();
DROP TRIGGER IF EXISTS connection_removed ON signin_leases;
CREATE TRIGGER connection_removed AFTER DELETE ON signin_leases FOR EACH ROW EXECUTE FUNCTION record_connection();
INSERT INTO connections(id,lease_id,machine_id,account_id,created_at,ended_at)
  SELECT id,id,machine_id,account_id,created_at,LEAST(ended_at,expires_at) FROM signin_leases
  WHERE ended_reason IS DISTINCT FROM 'handoff' ON CONFLICT DO NOTHING;

-- How long a session lasted.
ALTER TABLE view_sessions ADD COLUMN IF NOT EXISTS ended_at timestamptz;
CREATE OR REPLACE FUNCTION record_session_end() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  NEW.ended_at := LEAST(now(),COALESCE(NEW.expires_at,now()));
  RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS session_ended ON view_sessions;
CREATE TRIGGER session_ended BEFORE UPDATE OF status ON view_sessions FOR EACH ROW
  WHEN (OLD.status='active' AND NEW.status NOT IN ('requested','connecting','active')) EXECUTE FUNCTION record_session_end();

-- A phone is drawn and named as one. It says so itself with its presence.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS phone boolean NOT NULL DEFAULT false;
UPDATE machines SET phone=true WHERE id IN (SELECT machine_id FROM push_registrations);
