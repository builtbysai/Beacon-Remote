// It said that it goes to sleep or shuts down, and nothing of it was heard since. Its other programs may have spoken in
// the same moment. A laptop in modern standby says it again every 15 seconds, and its programs may speak in between while
// it sleeps on (ADR 0124); awake, it says so at once.
export const goneSql = `EXISTS (
    SELECT 1 FROM boot_agents gone_boot WHERE gone_boot.machine_id=m.id AND gone_boot.state IN ('asleep','off')
      AND COALESCE(m.last_seen_at<=gone_boot.last_seen_at+interval '20 seconds',true))`;
// Static SQL for a machines row aliased as m. Boot presence can make a recent
// interactive heartbeat unavailable, but can never make a stale one available.
// Use the same rule in inventory and session admission, including helper access.
export const interactiveReadySql = `COALESCE((m.revoked_at IS NULL
  AND m.last_seen_at>now()-interval '45 seconds'
  AND NOT EXISTS (
    SELECT 1 FROM signin_endpoints readiness_signin WHERE readiness_signin.machine_id=m.id
      AND readiness_signin.enabled AND readiness_signin.state='sign-in'
      AND readiness_signin.last_seen_at>now()-interval '15 seconds'
  )
  AND NOT EXISTS (
    SELECT 1 FROM boot_agents readiness_boot WHERE readiness_boot.machine_id=m.id
      AND readiness_boot.last_seen_at>now()-interval '45 seconds'
      AND readiness_boot.state IN ('signed-out','locked')
  )
  AND NOT ${goneSql}),false)`;
