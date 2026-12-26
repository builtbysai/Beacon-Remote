-- ADR 0061 for the sign-in connection: the signature with which the computer's own key vouched for this sign-in
-- service's key. The server passes it to the viewer, which checks it against the key it remembers for the computer.
-- All public values. Null for a service set up before this: the viewer then asks for sign-in access to be set up again.
ALTER TABLE signin_endpoints ADD COLUMN IF NOT EXISTS binding_timestamp bigint;
ALTER TABLE signin_endpoints ADD COLUMN IF NOT EXISTS binding_nonce uuid;
ALTER TABLE signin_endpoints ADD COLUMN IF NOT EXISTS binding_signature text;
