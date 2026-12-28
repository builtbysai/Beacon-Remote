-- Where to reach a phone whose app is asleep (ADR 0091). The address opens nothing: a message only makes the app ask the
-- server what is current. One per phone, gone with it, and with "Go offline".
CREATE TABLE IF NOT EXISTS push_registrations (
  machine_id uuid PRIMARY KEY REFERENCES machines(id) ON DELETE CASCADE,
  token text NOT NULL UNIQUE,
  updated_at timestamptz NOT NULL DEFAULT now()
);
