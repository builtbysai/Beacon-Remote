-- ADR 0068: a sign-in worker may continue onto its owner's desktop ("owner-desktop"). Additive: older backends and
-- endpoints never write the new value, and the backend accepts it only with CONSOLE_CONTINUITY_ENABLED.
ALTER TABLE signin_endpoints DROP CONSTRAINT IF EXISTS signin_endpoints_state_check;
ALTER TABLE signin_endpoints ADD CONSTRAINT signin_endpoints_state_check
  -- 'other-user' (031) is allowed here too: every migration re-runs in order, so this one must not narrow it again.
  CHECK (state IN ('unavailable','sign-in','signed-in','owner-desktop','other-user'));
-- A ready worker exists only on the sign-in screen or, continuing, on the owner's desktop.
ALTER TABLE signin_endpoints DROP CONSTRAINT IF EXISTS signin_endpoints_check;
ALTER TABLE signin_endpoints ADD CONSTRAINT signin_endpoints_check
  CHECK (NOT worker_ready OR state IN ('sign-in','owner-desktop'));
