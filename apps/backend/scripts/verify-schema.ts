import { Pool } from "pg";

if (!process.env.DATABASE_URL) throw new Error("DATABASE_URL required");
const pool = new Pool({ connectionString: process.env.DATABASE_URL });
try {
  const expected: Record<string, string[]> = {
    passkeys: ["id", "account_id", "public_key", "counter", "name"],
    signin_links: ["token_hash", "email", "expires_at"],
    boot_agents: [
      "machine_id",
      "public_key",
      "last_seen_at",
      "state",
      "state_since",
    ],
    machine_timeline: ["id", "machine_id", "state", "at"],
    machine_looks: [
      "id",
      "target_machine_id",
      "via_machine_id",
      "macs",
      "created_at",
      "delivered_at",
      "answer",
      "answered_at",
    ],
    team_invites: [
      "id",
      "owner_account_id",
      "email",
      "role",
      "group_name",
      "tools",
      "may_restart",
      "created_at",
    ],
    signin_endpoints: [
      "approved_viewers",
      "person_viewers",
      "machine_id",
      "public_key",
      "enabled",
      "version",
      "instance_id",
      "console_session_id",
      "state",
      "worker_ready",
      "worker_public_key",
      "last_seen_at",
    ],
    signin_leases: [
      "id",
      "machine_id",
      "account_id",
      "browser_token_hash",
      "endpoint_version",
      "policy_version",
      "instance_id",
      "console_session_id",
      "expires_at",
      "deadline",
      "ended_at",
      "ended_reason",
      "handoff_expires_at",
      "handoff_session_id",
      "created_at",
    ],
    view_sessions: [
      "id",
      "account_id",
      "machine_id",
      "source",
      "capability",
      "token_hash",
      "expires_at",
      "status",
      "created_at",
      "approval",
      "policy_version",
      "display_id",
      "relationship_id",
      "handoff_browser_token_hash",
      "driving",
      "tools",
      "viewer_key",
      "control_asked_at",
      "host_instance_id",
      "host_console_session_id",
      "ended_at",
    ],
    machine_access: [
      "machine_id",
      "mode",
      "allow_control",
      "version",
      "updated_at",
      "helpers_unattended",
    ],
    account_recoveries: [
      "token_hash",
      "account_id",
      "expires_at",
      "claimed_at",
    ],
    viewer_browsers: [
      "id",
      "account_id",
      "viewer_key",
      "label",
      "created_at",
      "last_used_at",
      "removed_at",
    ],
    viewer_approvals: [
      "machine_id",
      "endpoint_key",
      "viewer_key",
      "approver_key",
      "issued_at_ms",
      "signature",
    ],
    connections: [
      "id",
      "lease_id",
      "machine_id",
      "account_id",
      "created_at",
      "ended_at",
    ],
    drive_connections: ["account_id", "refresh_token", "connected_at"],
    push_registrations: ["machine_id", "token", "updated_at"],
    phone_alerts: [
      "machine_id",
      "security",
      "devices",
      "people",
      "quiet_from",
      "quiet_to",
      "time_zone",
      "since",
      "shown",
      "knocked",
      "prompts",
      "prompts_shown",
      "prompts_knocked",
    ],
    computer_prompts: [
      "id",
      "kind",
      "machine_id",
      "program",
      "publisher",
      "opened_at",
      "seen_at",
      "closed_at",
    ],
    event_log: ["id", "account_id", "visit", "at", "name", "detail", "times"],
    error_reports: [
      "fingerprint",
      "source",
      "kind",
      "build",
      "message",
      "place",
      "times",
      "first_at",
      "last_at",
    ],
    account_notices: [
      "id",
      "account_id",
      "kind",
      "detail",
      "browser",
      "created_at",
    ],
    sign_in_failures: ["account_id", "failures", "since", "warned_at"],
    account_mfa: [
      "account_id",
      "secret",
      "enabled_at",
      "last_step",
      "failures",
      "locked_until",
      "recovery",
    ],
    support_relationships: [
      "id",
      "machine_id",
      "helper_account_id",
      "capability",
      "expires_at",
      "created_at",
      "revoked_at",
      "tools",
      "may_restart",
      "may_admin",
    ],
    support_invitations: [
      "code_hash",
      "machine_id",
      "capability",
      "expires_at",
      "claimed_at",
      "claimed_by",
      "created_at",
    ],
    account_invitations: ["token_hash", "expires_at", "claimed_at"],
    accounts: [
      "id",
      "email",
      "password_hash",
      "created_at",
      "optional_mail",
      "notices_seen_at",
      "notify_status",
    ],
    browser_sessions: [
      "token_hash",
      "account_id",
      "expires_at",
      "viewer_key",
      "browser",
      "time_zone",
    ],
    enrollments: [
      "code_hash",
      "account_id",
      "expires_at",
      "claimed_at",
      "machine_id",
      "cancelled_at",
    ],
    machines: [
      "id",
      "account_id",
      "name",
      "public_key",
      "last_seen_at",
      "host_instance_id",
      "host_console_session_id",
      "revoked_at",
      "created_at",
      "displays",
      "viewer_limit",
      "person_tools",
      "tags",
      "note",
      "favourite",
      "idle_minutes",
      "idle_end",
      "home_only",
      "reported_offline",
      "phone",
      "linux",
      "health",
      "low_drives",
      "terminal_finish",
      "terminal_finish_ready",
      "stay_reachable",
      "stay_reachable_ready",
      "terminal_linger_lease",
      "terminal_linger_until",
      "terminal_linger_seen_at",
      "terminal_stop_at",
      "looks_ready",
    ],
    heartbeat_nonces: ["machine_id", "nonce", "received_at"],
    audit_events: ["id", "account_id", "machine_id", "action", "occurred_at"],
  };
  const result = await pool.query<{ table_name: string; column_name: string }>(
    "SELECT table_name,column_name FROM information_schema.columns WHERE table_schema='public'",
  );
  const actual = new Set(
    result.rows.map((r) => `${r.table_name}.${r.column_name}`),
  );
  for (const [table, columns] of Object.entries(expected)) {
    for (const column of columns) {
      if (!actual.has(`${table}.${column}`))
        throw new Error(`Missing schema column ${table}.${column}`);
    }
  }
  const duration = await pool.query<{ is_nullable: string }>(
    "SELECT is_nullable FROM information_schema.columns WHERE table_schema='public' AND table_name='view_sessions' AND column_name='expires_at'",
  );
  if (duration.rows[0]?.is_nullable !== "YES")
    throw new Error("Missing development session duration migration");
  const requiredConstraints = [
    "signin_endpoints_pkey",
    "signin_endpoints_machine_id_fkey",
    "signin_endpoints_public_key_key",
    "signin_worker_key_length",
    "signin_leases_pkey",
    "signin_leases_machine_id_fkey",
    "signin_leases_account_id_fkey",
    "signin_leases_browser_token_hash_fkey",
    "view_sessions_pkey",
    "view_sessions_account_id_fkey",
    "view_sessions_machine_id_fkey",
    "view_sessions_source_check",
    "view_sessions_capability_check",
    "view_sessions_control_source",
    "view_sessions_status_check",
    "account_invitations_pkey",
    "accounts_pkey",
    "accounts_email_key",
    "browser_sessions_pkey",
    "browser_sessions_account_id_fkey",
    "enrollments_pkey",
    "enrollments_account_id_fkey",
    "enrollments_machine_id_fkey",
    "machines_pkey",
    "machines_account_id_fkey",
    "machines_public_key_key",
    "machines_public_key_check",
    "heartbeat_nonces_pkey",
    "heartbeat_nonces_machine_id_fkey",
    "audit_events_pkey",
    "audit_events_account_id_fkey",
    "audit_events_machine_id_fkey",
  ];
  const constraints = await pool.query<{ conname: string }>(
    "SELECT conname FROM pg_constraint WHERE connamespace='public'::regnamespace",
  );
  const names = new Set(constraints.rows.map((r) => r.conname));
  for (const name of requiredConstraints)
    if (!names.has(name)) throw new Error(`Missing schema constraint ${name}`);
  const sessionIndex = await pool.query(
    "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid WHERE c.relname='view_sessions_one_driver' AND i.indisunique AND i.indisvalid AND i.indpred IS NOT NULL",
  );
  if (!sessionIndex.rowCount)
    throw new Error("Missing single-driver uniqueness index");
  const signinIndex = await pool.query(
    "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid WHERE c.relnamespace='public'::regnamespace AND c.relname='signin_one_controller' AND i.indisunique AND i.indisvalid AND i.indpred IS NOT NULL",
  );
  if (!signinIndex.rowCount)
    throw new Error("Missing sign-in controller uniqueness index");
  const workerIndex = await pool.query(
    "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid WHERE c.relnamespace='public'::regnamespace AND c.relname='signin_worker_key_unique' AND i.indisunique AND i.indisvalid AND i.indpred IS NOT NULL",
  );
  if (!workerIndex.rowCount)
    throw new Error("Missing sign-in worker-key uniqueness index");
  const role = await pool.query<{
    rolsuper: boolean;
    rolcreatedb: boolean;
    rolcreaterole: boolean;
  }>(
    "SELECT rolsuper,rolcreatedb,rolcreaterole FROM pg_roles WHERE rolname=current_user",
  );
  if (
    process.env.NODE_ENV === "production" &&
    Object.values(role.rows[0]!).some(Boolean)
  )
    throw new Error(
      "Production application role must not administer PostgreSQL",
    );
  console.log("Identity schema and application role verification passed.");
} finally {
  await pool.end();
}
