-- ADR 0068: the console is signed in by someone other than the owner ("other-user"). Additive: only a continuity
-- backend accepts it, and the viewer then ends at once instead of waiting for a desktop that is not the owner's.
ALTER TABLE signin_endpoints DROP CONSTRAINT IF EXISTS signin_endpoints_state_check;
ALTER TABLE signin_endpoints ADD CONSTRAINT signin_endpoints_state_check
  CHECK (state IN ('unavailable','sign-in','signed-in','owner-desktop','other-user'));
