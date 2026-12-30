// ADR 0048 authorization boundary. This module never captures, injects input,
// launches a worker, or carries media. Readiness is not media proof.
import type { SignRemoval } from "./removal-order.js";
import { createHash, randomUUID } from "node:crypto";
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool, PoolClient } from "pg";
import { z } from "zod";
import {
  signinBinding,
  signinBindingMessage,
  signinHeartbeat,
  viewerPlace,
  type ViewerPlace,
  signinHeartbeatMessage,
  signinLeaseProof,
  signinLeaseProofMessage,
  signinPendingProof,
  signinPendingProofMessage,
  signinDisableProof,
  signinDisableMessage,
  signinWakeProof,
  signinWakeProofMessage,
} from "../../../packages/protocol/src/index.js";
import type { Config } from "./config.js";
import type { Tell } from "./account-notices.js";
import {
  personMayAdminister,
  signinLiveLease as liveLease,
  signinLeaseJoins as leaseJoins,
  signinValidSignature as validSignature,
  consumeSigninNonce as nonce,
} from "./signin-shared.js";
import { registerSigninSignaling } from "./signin-signaling.js";
import { registerSigninHandoff } from "./signin-handoff.js";
import { machinePolling, viewerPolling } from "./machine-polling.js";

const pathSchema = z.object({ id: z.uuid() });
// Locked and reporting, but without a worker on the password prompt (the lock-screen
// picture is up), for an owner whose trusted access includes control.
const wakeableEndpoint = `(e.enabled AND e.state='unavailable' AND e.worker_ready=false
  AND e.console_session_id BETWEEN 1 AND 4294967294 AND e.last_seen_at>now()-interval '15 seconds'
  AND EXISTS (SELECT 1 FROM machine_access p WHERE p.machine_id=m.id AND p.mode='trusted' AND p.allow_control))`;
// ADR 0068 stage 3 (one path, with continuity on): a signed-in console with nothing running may also be asked; the
// computer starts a worker on its owner's own desktop (it alone can tell that the console's user is the owner).
const attachableEndpoint = `(e.enabled AND e.state='signed-in' AND e.worker_ready=false
  AND e.console_session_id BETWEEN 1 AND 4294967294 AND e.last_seen_at>now()-interval '15 seconds'
  AND EXISTS (SELECT 1 FROM machine_access p WHERE p.machine_id=m.id AND p.mode='trusted' AND p.allow_control))`;
// The owner ($2), or a person they allowed (ADR 0097; $3: this server offers it, $4: the browser's session).
const mayConnect = `(m.account_id=$2 OR ($3::boolean AND ${personMayAdminister("$2::uuid", "(SELECT viewer_key FROM browser_sessions WHERE token_hash=$4)")}))`;
// The owner's Connect goes first: for this long after it ended a person's connection, that person cannot come back.
/** How long a page whose connection went on elsewhere keeps from coming back by itself (ADR 0120). */
const GO_ON_MS = 60_000;
const OWNER_FIRST_MS = 30_000;
const digest = (text: string) =>
  createHash("sha256").update(text).digest("hex");
async function endLeases(
  client: PoolClient,
  machine: string,
  preserveHandoff = false,
) {
  const ended = await client.query<{ id: string }>(
    "UPDATE signin_leases SET ended_at=COALESCE(ended_at,now()),ended_reason='invalidated',handoff_expires_at=NULL WHERE machine_id=$1 AND (ended_at IS NULL OR (handoff_expires_at IS NOT NULL AND NOT $2)) RETURNING id",
    [machine, preserveHandoff],
  );
  return ended.rows.map((row) => row.id);
}

async function disableEndpoint(client: PoolClient, machine: string) {
  await client.query(
    "UPDATE signin_endpoints SET enabled=false,version=version+1,worker_ready=false,last_seen_at=NULL,worker_public_key=NULL WHERE machine_id=$1",
    [machine],
  );
  const leases = await client.query<{
    id: string;
    handoff_session_id: string | null;
  }>(
    `UPDATE signin_leases SET ended_at=COALESCE(ended_at,now()),ended_reason='invalidated',handoff_expires_at=NULL
     WHERE machine_id=$1 AND (ended_at IS NULL OR handoff_expires_at IS NOT NULL OR handoff_session_id IN
       (SELECT id FROM view_sessions WHERE status IN ('requested','connecting','active')))
     RETURNING id,handoff_session_id`,
    [machine],
  );
  const desktop = leases.rows.flatMap((row) =>
    row.handoff_session_id ? [row.handoff_session_id] : [],
  );
  if (desktop.length)
    await client.query(
      "UPDATE view_sessions SET status='ended' WHERE id=ANY($1::uuid[]) AND status IN ('requested','connecting','active')",
      [desktop],
    );
  return { leases: leases.rows.map((row) => row.id), desktop };
}

export function registerSigninAuthority(
  app: FastifyInstance,
  pool: Pool,
  config: Config,
  owner: (request: FastifyRequest) => Promise<string | null>,
  stopDesktop: (id: string) => Promise<void>,
  // Tells an ordinary connection whether its input counts; false when the computer cannot be told.
  tellDriver: (id: string, driving: boolean) => boolean,
  signRemoval: SignRemoval,
  tell: Tell,
) {
  const enabled =
    config.SIGNIN_AUTHORITY_ENABLED === "true" &&
    config.CONTROL_ENABLED === "true" &&
    Boolean(config.SESSION_SECRET);
  const mediaEnabled = enabled && config.SIGNIN_MEDIA_ENABLED === "true";
  const continuity =
    mediaEnabled && config.CONSOLE_CONTINUITY_ENABLED === "true";
  // With continuity: also a signed-in owner's console (stage 3), and a ready worker already on the owner's desktop.
  const askable = continuity
    ? `(${wakeableEndpoint} OR ${attachableEndpoint})`
    : wakeableEndpoint;
  const readyState = continuity
    ? "e.state IN ('sign-in','owner-desktop')"
    : "e.state='sign-in'";
  const signaling = registerSigninSignaling(
    app,
    pool,
    config,
    owner,
    mediaEnabled,
  );
  // The handoff to a second (desktop helper) connection is retired with continuity: one connection throughout.
  registerSigninHandoff(
    app,
    pool,
    owner,
    mediaEnabled && !continuity,
    signaling.stopLease,
  );
  // ADR 0097: whether people the owner allowed connect at all. Off, whatever was open before the restart ends.
  const people = mediaEnabled && config.PERSON_ADMINISTRATOR_ENABLED === "true";
  if (!people)
    app.addHook("onReady", async () => {
      await pool.query(
        `UPDATE signin_leases s SET ended_at=now(),ended_reason='invalidated',handoff_expires_at=NULL FROM machines m
         WHERE m.id=s.machine_id AND m.account_id<>s.account_id AND s.ended_at IS NULL`,
      );
    });
  const browserOf = (request: FastifyRequest) =>
    digest(request.cookies.remote_session ?? "");
  const ownerComes = new Map<string, number>();
  const ownerFirst = (machine: string) => {
    const until = ownerComes.get(machine);
    if (until !== undefined && until <= Date.now()) ownerComes.delete(machine);
    return ownerComes.has(machine);
  };
  // ADR 0120: where the owner is on each computer (the names of a tool and a display), and which browser went on with a
  // connection of another one. Kept in memory: both only matter while a connection lasts.
  const places = new Map<string, { lease: string; place: ViewerPlace }>();
  const movedTo = new Map<string, { browser: string; until: number }>();
  /** Whether another browser of the owner went on here a moment ago: this one does not take it back by itself. */
  const movedAway = (machine: string, browser: string) => {
    const moved = movedTo.get(machine);
    if (moved && moved.until <= Date.now()) movedTo.delete(machine);
    return movedTo.has(machine) && moved!.browser !== browser;
  };
  const endPersons = async (ids: string[]) => {
    await pool.query(
      "UPDATE signin_leases SET ended_at=now(),ended_reason='invalidated',handoff_expires_at=NULL WHERE id=ANY($1::uuid[]) AND ended_at IS NULL",
      [ids],
    );
    await signaling.stopLeases(ids);
  };
  // A viewer's request to raise the password prompt on a locked console. One
  // backend owns each database (deployment.md), so a short in-memory entry is
  // enough; it is a yes/no for the endpoint and never a lease or grant.
  const wakeRequests = new Map<string, { console: number; expires: number }>();
  // Computers holding a long poll on /api/signin/wake, woken when a viewer asks (one process holds this map).
  const wakeWaiters = new Map<string, Set<() => void>>();
  // Shutting down (a deploy): answer every held poll now rather than hold the close for up to the wait.
  app.addHook("preClose", async () => {
    for (const waiters of [...wakeWaiters.values()])
      for (const wakeUp of [...waiters]) wakeUp();
  });
  const takeWake = (machineId: string, console: number) => {
    const pending = wakeRequests.get(machineId);
    if (pending && pending.expires <= Date.now())
      wakeRequests.delete(machineId);
    const wake =
      pending !== undefined &&
      pending.expires > Date.now() &&
      pending.console === console;
    if (wake) wakeRequests.delete(machineId);
    return wake;
  };
  // Local Disable must still lower backend authority when rollout is off or
  // the worker has already exited. Only the separately registered service key
  // can sign this purpose; no request here can enable access or launch a worker.
  app.post("/api/signin/disable", machinePolling, async (request, reply) => {
    const parsed = signinDisableProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid Disable proof" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Disable rejected" });
    const client = await pool.connect();
    let stopped: Awaited<ReturnType<typeof disableEndpoint>>;
    try {
      await client.query("BEGIN");
      const endpoint = (
        await client.query<{ public_key: Buffer; account_id: string }>(
          `SELECT e.public_key,m.account_id FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
         WHERE m.id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL
         FOR NO KEY UPDATE OF m FOR UPDATE OF e`,
          [proof.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !validSignature(
          endpoint.public_key,
          signinDisableMessage(proof),
          proof.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Disable rejected" });
      }
      if (!(await nonce(client, proof.machineId, proof.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Disable rejected" });
      }
      stopped = await disableEndpoint(client, proof.machineId);
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'signin.authority.locally_disabled')",
        [endpoint.account_id, proof.machineId],
      );
      await client.query("COMMIT");
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
    await signaling.stopLeases(stopped.leases);
    await Promise.all(stopped.desktop.map((id) => stopDesktop(id)));
    return { ok: true };
  });
  app.post("/api/agent/signin-binding", async (request, reply) => {
    const parsed = signinBinding.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid sign-in binding" });
    if (!enabled && parsed.data.publicKey !== null)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const b = parsed.data;
    if (Math.abs(Date.now() - b.timestamp) > 30_000)
      return reply.code(401).send({ error: "Binding rejected" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const machine = (
        await client.query<{ public_key: Buffer; account_id: string }>(
          "SELECT public_key,account_id FROM machines WHERE id=$1 AND revoked_at IS NULL AND support_link_id IS NULL FOR NO KEY UPDATE",
          [b.machineId],
        )
      ).rows[0];
      if (
        !machine ||
        !validSignature(
          machine.public_key,
          signinBindingMessage(b),
          b.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Binding rejected" });
      }
      if (!(await nonce(client, b.machineId, b.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Binding rejected" });
      }
      let disabled: Awaited<ReturnType<typeof disableEndpoint>> | undefined;
      if (b.publicKey) {
        const key = Buffer.from(b.publicKey, "base64");
        const reused = await client.query(
          "SELECT 1 FROM machines WHERE public_key=$1 UNION ALL SELECT 1 FROM boot_agents WHERE public_key=$1 UNION ALL SELECT 1 FROM signin_endpoints WHERE (public_key=$1 AND machine_id<>$2) OR worker_public_key=$1",
          [key, b.machineId],
        );
        if (reused.rowCount) {
          await client.query("ROLLBACK");
          return reply
            .code(400)
            .send({ error: "A separate sign-in identity is required" });
        }
        await client.query(
          `INSERT INTO signin_endpoints(machine_id,public_key,enabled,binding_timestamp,binding_nonce,binding_signature)
          VALUES ($1,$2,true,$3,$4,$5)
          ON CONFLICT (machine_id) DO UPDATE SET public_key=$2,enabled=true,version=signin_endpoints.version+1,
            binding_timestamp=$3,binding_nonce=$4,binding_signature=$5,approved_viewers=NULL,person_viewers='{}',
            instance_id=NULL,console_session_id=NULL,last_seen_at=NULL,state='unavailable',worker_ready=false,worker_public_key=NULL`,
          // The signature is kept for the viewer, which checks it itself (ADR 0061).
          [b.machineId, key, b.timestamp, b.nonce, b.signature],
        );
      } else {
        disabled = await disableEndpoint(client, b.machineId);
      }
      const stoppedLeases =
        disabled?.leases ?? (await endLeases(client, b.machineId));
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
        [
          machine.account_id,
          b.machineId,
          b.publicKey
            ? "signin.authority.enabled"
            : "signin.authority.disabled",
        ],
      );
      await client.query("COMMIT");
      void signaling.stopLeases(stoppedLeases);
      if (disabled)
        await Promise.all(disabled.desktop.map((id) => stopDesktop(id)));
      return { ok: true };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });

  app.post("/api/signin/heartbeat", machinePolling, async (request, reply) => {
    if (!enabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = signinHeartbeat.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid sign-in heartbeat" });
    const b = parsed.data;
    if (Math.abs(Date.now() - b.timestamp) > 30_000)
      return reply.code(401).send({ error: "Presence rejected" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      // Every transition uses the same machine lock as ordinary sessions and revocation.
      const endpoint = (
        await client.query<{
          public_key: Buffer;
          instance_id: string | null;
          console_session_id: string | null;
          worker_public_key: Buffer | null;
          revoked_at: Date | null;
          uninstall_requested_at: Date | null;
        }>(
          `SELECT e.public_key,e.instance_id,e.console_session_id,e.worker_public_key,m.revoked_at,m.uninstall_requested_at FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
         WHERE m.id=$1 AND m.support_link_id IS NULL AND (e.enabled OR m.uninstall_requested_at IS NOT NULL) FOR UPDATE OF m,e`,
          [b.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !validSignature(
          endpoint.public_key,
          signinHeartbeatMessage(b),
          b.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Presence rejected" });
      }
      // Only a correctly signed heartbeat learns this: the owner removed the computer, so the endpoint may remove
      // itself. It is lower-only and never answered to an unsigned or mis-signed request.
      if (endpoint.revoked_at) {
        await client.query("ROLLBACK");
        // As for the boot service: revoking alone removes nothing, and programs since ADR 0081 obey only the order.
        const requestedAt = endpoint.uninstall_requested_at;
        if (!requestedAt)
          return reply.code(401).send({ error: "Presence rejected" });
        return reply.code(410).send({
          error: "This computer was removed",
          removed: true,
          removal: signRemoval({
            component: "signin",
            machineId: b.machineId,
            componentKey: endpoint.public_key,
            requestNonce: b.nonce,
            requestedAt,
          }),
        });
      }
      if (!(await nonce(client, b.machineId, b.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Presence rejected" });
      }
      // A worker continues onto the owner's desktop only where the operator turned that on (ADR 0068). A signed
      // report of it otherwise ends the sign-in authority at once, as signing in always did.
      if (b.state === "owner-desktop" && !continuity) {
        const stoppedLeases = await endLeases(client, b.machineId);
        await client.query(
          "UPDATE signin_endpoints SET worker_ready=false WHERE machine_id=$1",
          [b.machineId],
        );
        await client.query("COMMIT");
        void signaling.stopLeases(stoppedLeases);
        return reply.code(409).send({ error: "Console continuity disabled" });
      }
      // Someone other than the owner signed in: kept only with continuity (the viewer ends at once on it).
      const state =
        b.state === "other-user" && !continuity ? "signed-in" : b.state;
      const workerKey = b.workerPublicKey
        ? Buffer.from(b.workerPublicKey, "base64")
        : null;
      const keyChanged =
        (endpoint.worker_public_key?.toString("base64") ?? null) !==
        (workerKey?.toString("base64") ?? null);
      const reused = workerKey
        ? await client.query(
            `SELECT 1 FROM machines WHERE public_key=$1 UNION ALL SELECT 1 FROM boot_agents WHERE public_key=$1
         UNION ALL SELECT 1 FROM signin_endpoints WHERE public_key=$1 OR (worker_public_key=$1 AND machine_id<>$2)`,
            [workerKey, b.machineId],
          )
        : null;
      if (
        reused?.rowCount ||
        (b.state === "sign-in" &&
          endpoint.worker_public_key &&
          endpoint.instance_id === b.instanceId &&
          keyChanged)
      ) {
        // A signed but inconsistent identity claim cannot keep old authority
        // alive. Consume the nonce, end grants and require a fresh worker.
        const stoppedLeases = await endLeases(client, b.machineId);
        await client.query(
          "UPDATE signin_endpoints SET worker_ready=false WHERE machine_id=$1",
          [b.machineId],
        );
        await client.query("COMMIT");
        void signaling.stopLeases(stoppedLeases);
        return reply.code(409).send({ error: "Worker identity rejected" });
      }
      const invalidates =
        endpoint.instance_id !== b.instanceId ||
        Number(endpoint.console_session_id) !== b.consoleSessionId ||
        !b.workerReady ||
        keyChanged;
      const stoppedLeases = invalidates
        ? await endLeases(
            client,
            b.machineId,
            b.state === "signed-in" &&
              Number(endpoint.console_session_id) === b.consoleSessionId,
          )
        : [];
      await client.query(
        `UPDATE signin_endpoints SET instance_id=$2,console_session_id=$3,state=$4,worker_ready=$5,last_seen_at=now(),worker_public_key=$6 WHERE machine_id=$1`,
        [
          b.machineId,
          b.instanceId,
          b.consoleSessionId,
          state,
          b.workerReady && workerKey !== null,
          workerKey,
        ],
      );
      await client.query(
        "DELETE FROM heartbeat_nonces WHERE machine_id=$1 AND received_at<now()-interval '2 minutes'",
        [b.machineId],
      );
      await client.query("COMMIT");
      if (invalidates) void signaling.stopLeases(stoppedLeases);
      // Presence replies grant no desktop credential or launch authority.
      return b.workerReady && workerKey !== null
        ? // Installed hosts reject unknown reply fields; only a continuity backend (ADR 0068) adds this one.
          {
            ok: true,
            mediaEnabled,
            ...(continuity ? { consoleContinuity: true } : {}),
          }
        : // Continuity is also what lets a signed-in owner's computer start a worker for a viewer (stage 3).
          { ok: true, ...(continuity ? { consoleContinuity: true } : {}) };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });

  app.get(
    "/api/machines/:id/signin-authority",
    viewerPolling,
    async (request, reply) => {
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const parsed = pathSchema.safeParse(request.params);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid computer" });
      const result = await pool.query(
        `SELECT e.enabled,e.state,
      COALESCE(e.enabled AND e.worker_ready AND e.worker_public_key IS NOT NULL AND e.instance_id IS NOT NULL
        AND e.console_session_id BETWEEN 1 AND 4294967294 AND ${readyState} AND e.last_seen_at>now()-interval '15 seconds'
        AND EXISTS (SELECT 1 FROM machine_access p WHERE p.machine_id=m.id AND p.mode='trusted' AND p.allow_control),false) AS "endpointReady",
      COALESCE(${askable},false) AS wakeable,m.account_id=$2 AS mine,
      EXISTS (SELECT 1 FROM signin_leases l WHERE l.machine_id=m.id AND l.account_id=m.account_id AND l.ended_at IS NULL
        AND l.expires_at>now()) AS "ownerConnected",
      (SELECT l.id FROM signin_leases l WHERE l.machine_id=m.id AND l.account_id=$2 AND l.ended_at IS NULL
        AND l.expires_at>now() AND l.browser_token_hash<>$4 LIMIT 1) AS "otherLease"
      FROM machines m LEFT JOIN signin_endpoints e ON e.machine_id=m.id
      WHERE m.id=$1 AND ${mayConnect} AND m.revoked_at IS NULL AND m.support_link_id IS NULL`,
        [parsed.data.id, account, people, browserOf(request)],
      );
      if (!result.rowCount)
        return reply.code(404).send({ error: "Computer unavailable" });
      // A person waits while the owner is connecting or connected.
      const yields =
        !result.rows[0].mine &&
        (ownerFirst(parsed.data.id) || result.rows[0].ownerConnected);
      const other = result.rows[0].mine && result.rows[0].otherLease;
      const kept = places.get(parsed.data.id);
      const elsewhere =
        result.rows[0].mine &&
        (other || movedAway(parsed.data.id, browserOf(request)));
      return {
        enabled: Boolean(result.rows[0].enabled),
        // A worker on the owner's desktop is, for the viewer, a signed-in computer.
        state:
          result.rows[0].state === "owner-desktop"
            ? "signed-in"
            : (result.rows[0].state ?? "unavailable"),
        endpointReady: enabled && !yields && result.rows[0].endpointReady,
        connectable: mediaEnabled && !yields && result.rows[0].endpointReady,
        wakeable: mediaEnabled && !yields && Boolean(result.rows[0].wakeable),
        ...(continuity ? { continuity: true } : {}),
        ...(yields ? { ownerFirst: true } : {}),
        ...(elsewhere
          ? {
              elsewhere:
                kept && kept.lease === other ? { place: kept.place } : {},
            }
          : {}),
      };
    },
  );

  app.post("/api/machines/:id/signin-wake", async (request, reply) => {
    if (request.headers.origin !== config.WEB_ORIGIN)
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    if (!mediaEnabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = pathSchema.safeParse(request.params);
    if (
      !parsed.success ||
      !z
        .object({})
        .strict()
        .safeParse(request.body ?? {}).success
    )
      return reply.code(400).send({ error: "Invalid wake request" });
    const endpoint = (
      await pool.query<{ console_session_id: string }>(
        `SELECT e.console_session_id FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
         WHERE m.id=$1 AND ${mayConnect} AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND ${askable}`,
        [parsed.data.id, account, people, browserOf(request)],
      )
    ).rows[0];
    if (!endpoint) return reply.code(404).send({ error: "Nothing to wake" });
    const expires = Date.now() + 30_000;
    wakeRequests.set(parsed.data.id, {
      console: Number(endpoint.console_session_id),
      expires,
    });
    for (const wakeUp of wakeWaiters.get(parsed.data.id) ?? []) wakeUp();
    await pool.query(
      "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'signin.wake.requested')",
      [account, parsed.data.id],
    );
    return { ok: true, expiresAtMillis: expires };
  });

  app.post("/api/signin/wake", machinePolling, async (request, reply) => {
    if (!mediaEnabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = signinWakeProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid wake proof" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Wake rejected" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const endpoint = (
        await client.query<{ public_key: Buffer }>(
          `SELECT e.public_key FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
           WHERE m.id=$1 AND m.revoked_at IS NULL AND e.enabled FOR UPDATE OF m,e`,
          [proof.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !validSignature(
          endpoint.public_key,
          signinWakeProofMessage(proof),
          proof.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Wake rejected" });
      }
      if (!(await nonce(client, proof.machineId, proof.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Wake rejected" });
      }
      await client.query("COMMIT");
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
    reply.header("Cache-Control", "no-store");
    const wait = proof.waitMillis ?? 0;
    const pending = wakeRequests.get(proof.machineId);
    const waiting =
      pending !== undefined &&
      pending.expires > Date.now() &&
      pending.console === proof.consoleSessionId;
    if (wait > 0 && !waiting) {
      // Long poll: hold the answer (no database connection held) until a viewer asks, the wait ends or the computer
      // goes away.
      await new Promise<void>((resolve) => {
        const waiters = wakeWaiters.get(proof.machineId) ?? new Set();
        wakeWaiters.set(proof.machineId, waiters);
        const done = () => {
          clearTimeout(timer);
          reply.raw.off("close", done);
          waiters.delete(done);
          if (!waiters.size && wakeWaiters.get(proof.machineId) === waiters)
            wakeWaiters.delete(proof.machineId);
          resolve();
        };
        const timer = setTimeout(done, wait);
        waiters.add(done);
        reply.raw.once("close", done);
      });
      // Gone while waiting: leave the request for its next poll.
      if (reply.raw.destroyed) return reply;
    }
    return { wake: takeWake(proof.machineId, proof.consoleSessionId) };
  });

  app.post(
    "/api/machines/:id/signin-authority/disable",
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const parsed = pathSchema.safeParse(request.params);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid computer" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const machine = await client.query(
          "SELECT 1 FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND support_link_id IS NULL FOR NO KEY UPDATE",
          [parsed.data.id, account],
        );
        if (!machine.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(404).send({ error: "Computer unavailable" });
        }
        const stopped = await disableEndpoint(client, parsed.data.id);
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'signin.authority.disabled')",
          [account, parsed.data.id],
        );
        await client.query("COMMIT");
        void signaling.stopLeases(stopped.leases);
        await Promise.all(stopped.desktop.map((id) => stopDesktop(id)));
        return { ok: true };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );

  // ADR 0120: the owner goes on with this computer on the browser that asks. Their connection from another browser ends;
  // this one then connects like any other, with its own approval at the computer.
  app.post("/api/machines/:id/signin-go-on", async (request, reply) => {
    if (request.headers.origin !== config.WEB_ORIGIN)
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const parsed = pathSchema.safeParse(request.params);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid computer" });
    const mine = await pool.query(
      "SELECT 1 FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND support_link_id IS NULL",
      [parsed.data.id, account],
    );
    if (!mine.rowCount)
      return reply.code(404).send({ error: "Computer unavailable" });
    // Before the other one ends, so that it cannot come back in between.
    movedTo.set(parsed.data.id, {
      browser: browserOf(request),
      until: Date.now() + GO_ON_MS,
    });
    const ended = await pool.query<{ id: string }>(
      `WITH ended AS (
        UPDATE signin_leases SET ended_at=now(),ended_reason='stopped',handoff_expires_at=NULL
        WHERE machine_id=$1 AND account_id=$2 AND ended_at IS NULL AND browser_token_hash<>$3 RETURNING id),
       noted AS (
        INSERT INTO audit_events(account_id,machine_id,action) SELECT $2,$1,'signin.lease.moved' FROM ended)
       SELECT id FROM ended`,
      [parsed.data.id, account, browserOf(request)],
    );
    await signaling.stopLeases(ended.rows.map((row) => row.id));
    return { ok: true };
  });

  app.post(
    "/api/signin/leases/:id/place",
    viewerPolling,
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const lease = pathSchema.safeParse(request.params);
      const place = viewerPlace.safeParse(request.body);
      if (!lease.success || !place.success)
        return reply.code(400).send({ error: "Invalid place" });
      const live = (
        await pool.query<{ machine_id: string }>(
          `SELECT s.machine_id FROM signin_leases s JOIN machines m ON m.id=s.machine_id
           WHERE s.id=$1 AND s.account_id=$2 AND m.account_id=$2 AND s.browser_token_hash=$3
             AND s.ended_at IS NULL AND s.expires_at>now()`,
          [lease.data.id, account, browserOf(request)],
        )
      ).rows[0];
      if (!live) return reply.code(404).send({ error: "Connection ended" });
      places.set(live.machine_id, { lease: lease.data.id, place: place.data });
      return { ok: true };
    },
  );

  // This is an authorization reservation for endpoint development, not a media
  // session. The public inventory and viewer must never infer connectability.
  app.post("/api/machines/:id/signin-leases", async (request, reply) => {
    if (request.headers.origin !== config.WEB_ORIGIN)
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    if (!mediaEnabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = pathSchema.safeParse(request.params);
    if (
      !parsed.success ||
      !z
        .object({})
        .strict()
        .safeParse(request.body ?? {}).success
    )
      return reply.code(400).send({ error: "Invalid sign-in lease" });
    if (movedAway(parsed.data.id, browserOf(request)))
      return reply.code(409).send({ error: "Open on another device" });
    // The owner's own earlier desktop connection to this computer (a closed tab still inside its reconnect window, a
    // fallback that never finished) gives way to their new Connect. A live sign-in lease (renewed every few seconds by
    // its viewer) and anyone else's session still block it below.
    const ownSessions = await pool.query<{ id: string }>(
      `SELECT s.id FROM view_sessions s JOIN machines m ON m.id=s.machine_id
       WHERE s.machine_id=$1 AND s.account_id=$2 AND m.account_id=$2
         AND s.status IN ('requested','connecting','active') AND s.expires_at>now()`,
      [parsed.data.id, account],
    );
    for (const session of ownSessions.rows) await stopDesktop(session.id);
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const endpoint = (
        await client.query<{
          version: string;
          policy_version: number;
          instance_id: string;
          console_session_id: string;
          owner: string;
          name: string;
        }>(
          `SELECT e.version,e.instance_id,e.console_session_id,(SELECT version FROM machine_access WHERE machine_id=m.id) AS policy_version,m.account_id AS owner,m.name
         FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
         WHERE m.id=$1 AND ${mayConnect} AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND e.enabled AND e.worker_ready
           AND EXISTS (SELECT 1 FROM machine_access p WHERE p.machine_id=m.id AND p.mode='trusted' AND p.allow_control)
           AND e.worker_public_key IS NOT NULL
           AND ${readyState} AND e.last_seen_at>now()-interval '15 seconds' FOR UPDATE OF m,e`,
          [parsed.data.id, account, people, browserOf(request)],
        )
      ).rows[0];
      if (!endpoint) {
        await client.query("ROLLBACK");
        return reply.code(404).send({ error: "Sign-in endpoint unavailable" });
      }
      const person = endpoint.owner !== account;
      if (person && ownerFirst(parsed.data.id)) {
        await client.query("ROLLBACK");
        return reply
          .code(409)
          .send({ error: "A controller is already active" });
      }
      await client.query(
        "UPDATE signin_leases SET ended_at=now(),ended_reason='expired' WHERE machine_id=$1 AND ended_at IS NULL AND expires_at<=now()",
        [parsed.data.id],
      );
      // Others may stay connected if the computer can serve one more (ADR 0076), but the owner drives.
      const busy = await client.query<{ full: boolean }>(
        `SELECT EXISTS (SELECT 1 FROM signin_leases WHERE machine_id=$1 AND ended_at IS NULL)
          OR (SELECT count(*) FROM view_sessions WHERE machine_id=$1 AND status IN ('requested','connecting','active') AND expires_at>now())
             >= CASE WHEN viewer_limit>1 THEN viewer_limit ELSE 1 END AS full FROM machines WHERE id=$1`,
        [parsed.data.id],
      );
      if (busy.rows[0]!.full && !person) {
        // One at a time, the owner first (ADR 0097): the person's connection ends, and the owner's page, which tries again
        // by itself, gets the next one.
        const others = await client.query<{ id: string }>(
          "SELECT id FROM signin_leases WHERE machine_id=$1 AND ended_at IS NULL AND account_id<>$2",
          [parsed.data.id, account],
        );
        if (others.rowCount) {
          await client.query("COMMIT");
          ownerComes.set(parsed.data.id, Date.now() + OWNER_FIRST_MS);
          await endPersons(others.rows.map((row) => row.id));
          return reply
            .code(409)
            .send({ error: "A controller is already active" });
        }
      }
      if (busy.rows[0]!.full) {
        await client.query("ROLLBACK");
        return reply
          .code(409)
          .send({ error: "A controller is already active" });
      }
      const drivers = await client.query<{ id: string }>(
        "UPDATE view_sessions SET driving=false WHERE machine_id=$1 AND driving AND status IN ('requested','connecting','active') RETURNING id",
        [parsed.data.id],
      );
      // A driver whose computer cannot be told to drop its input is disconnected instead.
      const untold = drivers.rows.filter((row) => !tellDriver(row.id, false));
      // Bind authority to the exact live browser login, endpoint generation and console.
      // Logging out, rebinding, console switch, or signed-in state cannot inherit it.
      const created = await client.query(
        `INSERT INTO signin_leases(id,machine_id,account_id,browser_token_hash,endpoint_version,instance_id,console_session_id,policy_version,expires_at)
        SELECT $1,$2,$3,b.token_hash,$5,$6,$7,$8,LEAST(now()+interval '15 seconds',b.expires_at) FROM browser_sessions b
        WHERE b.token_hash=$4 AND b.account_id=$3 AND b.expires_at>now() RETURNING id,expires_at`,
        [
          randomUUID(),
          parsed.data.id,
          account,
          digest(request.cookies.remote_session ?? ""),
          endpoint.version,
          endpoint.instance_id,
          endpoint.console_session_id,
          endpoint.policy_version,
        ],
      );
      if (!created.rowCount) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Sign in required" });
      }
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action,actor_account_id) VALUES ($1,$2,'signin.lease.requested',$3)",
        [endpoint.owner, parsed.data.id, person ? account : null],
      );
      // A reconnection within half a minute continues the same line of the history (047) and is not told again.
      const fresh =
        person &&
        Boolean(
          (
            await client.query(
              `WITH started AS (SELECT 1 FROM connections WHERE id=$1 AND lease_id=$1)
               INSERT INTO audit_events(account_id,machine_id,action,actor_account_id)
               SELECT $2,$3,'support.administrator.connected',$4 FROM started RETURNING id`,
              [created.rows[0].id, endpoint.owner, parsed.data.id, account],
            )
          ).rowCount,
        );
      if (!person) ownerComes.delete(parsed.data.id);
      await client.query("COMMIT");
      if (fresh) {
        const who = await pool.query<{ email: string }>(
          "SELECT email FROM accounts WHERE id=$1",
          [account],
        );
        void tell(endpoint.owner, "helper-connected", [
          who.rows[0]?.email ?? "",
          endpoint.name,
        ]);
      }
      for (const row of untold) await stopDesktop(row.id);
      return {
        id: created.rows[0].id,
        scope: "windows:sign-in",
        expiresAtMillis: created.rows[0].expires_at.getTime(),
        connectable: mediaEnabled,
        files: false,
        clipboard: false,
        audio: false,
        recording: false,
        automation: false,
      };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });

  app.post(
    "/api/signin/leases/:id/renew",
    viewerPolling,
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      if (!mediaEnabled)
        return reply.code(503).send({ error: "Sign-in authority disabled" });
      const parsed = pathSchema.safeParse(request.params);
      if (
        !parsed.success ||
        !z
          .object({})
          .strict()
          .safeParse(request.body ?? {}).success
      )
        return reply.code(400).send({ error: "Invalid sign-in lease" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        // Lock the machine before any lease/policy/browser row, matching worker
        // upgrade and transport teardown even when those race this renewal.
        await client.query(
          "SELECT m.id FROM machines m JOIN signin_leases s ON s.machine_id=m.id WHERE s.id=$1 FOR UPDATE OF m",
          [parsed.data.id],
        );
        const current = await client.query(
          `SELECT s.id ${leaseJoins} WHERE s.id=$1 AND s.account_id=$2 AND s.browser_token_hash=$3 AND ${liveLease} FOR UPDATE OF m,e,s,b,p`,
          [
            parsed.data.id,
            account,
            digest(request.cookies.remote_session ?? ""),
          ],
        );
        if (!current.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(404).send({ error: "Sign-in lease unavailable" });
        }
        // Five minutes is the most for the Windows password screen. Once the computer reports its owner's own desktop,
        // this is their whole session (ADR 0068), so it may last as long as any other: it used to drop and reconnect
        // every five minutes. The 15 seconds between renewals stay.
        await client.query(
          `UPDATE signin_leases s SET deadline=GREATEST(s.deadline,s.created_at+make_interval(hours=>$2))
           FROM signin_endpoints e WHERE s.id=$1 AND e.machine_id=s.machine_id AND e.state='owner-desktop'`,
          [parsed.data.id, config.SESSION_MAX_HOURS ?? 12],
        );
        const renewed = await client.query(
          `UPDATE signin_leases s SET expires_at=LEAST(now()+interval '15 seconds',s.deadline,b.expires_at)
        FROM browser_sessions b WHERE s.id=$1 AND b.token_hash=s.browser_token_hash RETURNING s.expires_at`,
          [parsed.data.id],
        );
        // Someone control was handed to may have left since: then this connection drives again (ADR 0076). Told while the
        // computer's row is locked, so it cannot cross a hand-over.
        const others = await client.query<{ driven: boolean }>(
          `SELECT EXISTS (SELECT 1 FROM view_sessions v JOIN signin_leases s ON s.machine_id=v.machine_id
           WHERE s.id=$1 AND v.driving AND v.status IN ('requested','connecting','active')) AS driven`,
          [parsed.data.id],
        );
        signaling.tellDriver(parsed.data.id, !others.rows[0]!.driven);
        await client.query("COMMIT");
        return {
          scope: "windows:sign-in",
          expiresAtMillis: renewed.rows[0].expires_at.getTime(),
        };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );

  app.post(
    "/api/signin/leases/:id/stop",
    viewerPolling,
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const parsed = pathSchema.safeParse(request.params);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid sign-in lease" });
      const client = await pool.connect();
      let changed: boolean;
      let desktop: string | undefined;
      try {
        await client.query("BEGIN");
        await client.query(
          "SELECT m.id FROM machines m JOIN signin_leases s ON s.machine_id=m.id WHERE s.id=$1 AND s.account_id=$2 FOR NO KEY UPDATE OF m",
          [parsed.data.id, account],
        );
        const stopped = await client.query(
          `WITH stopped AS (
      UPDATE signin_leases SET ended_at=COALESCE(ended_at,now()),ended_reason='stopped',handoff_expires_at=NULL
        WHERE id=$1 AND account_id=$2 AND ended_reason IS DISTINCT FROM 'stopped' RETURNING machine_id)
      INSERT INTO audit_events(account_id,machine_id,action) SELECT $2,machine_id,'signin.lease.stopped' FROM stopped RETURNING machine_id`,
          [parsed.data.id, account],
        );
        changed = Boolean(stopped.rowCount);
        desktop =
          (
            await client.query(
              "SELECT handoff_session_id FROM signin_leases WHERE id=$1 AND account_id=$2",
              [parsed.data.id, account],
            )
          ).rows[0]?.handoff_session_id ?? undefined;
        if (desktop)
          await client.query(
            "UPDATE view_sessions SET status='ended' WHERE id=$1 AND status IN ('requested','connecting','active')",
            [desktop],
          );
        await client.query("COMMIT");
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
      if (changed) await signaling.stopLease(parsed.data.id);
      if (desktop) await stopDesktop(desktop);
      return { ok: true, changed };
    },
  );

  // Discovery conveys no media grant. The endpoint must separately authorize
  // the returned ID, with a fresh proof and nonce, before worker delivery.
  app.post("/api/signin/pending", machinePolling, async (request, reply) => {
    if (!mediaEnabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = signinPendingProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid sign-in discovery proof" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Discovery rejected" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const endpoint = (
        await client.query<{ public_key: Buffer }>(
          `SELECT e.public_key FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
           WHERE m.id=$1 AND m.revoked_at IS NULL AND e.enabled FOR UPDATE OF m,e`,
          [proof.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !validSignature(
          endpoint.public_key,
          signinPendingProofMessage(proof),
          proof.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Discovery rejected" });
      }
      if (!(await nonce(client, proof.machineId, proof.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Discovery rejected" });
      }
      const lease = (
        await client.query<{ id: string }>(
          `SELECT s.id ${leaseJoins}
           WHERE s.machine_id=$1 AND s.instance_id=$2 AND s.console_session_id=$3 AND ${liveLease}
           ORDER BY s.id LIMIT 1`,
          [proof.machineId, proof.instanceId, proof.consoleSessionId],
        )
      ).rows[0];
      // Consume valid proofs even when no current lease matches.
      await client.query("COMMIT");
      reply.header("Cache-Control", "no-store");
      return { leaseId: lease?.id ?? null };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });
  app.post("/api/signin/authorize", machinePolling, async (request, reply) => {
    if (!mediaEnabled)
      return reply.code(503).send({ error: "Sign-in authority disabled" });
    const parsed = signinLeaseProof.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid sign-in proof" });
    const proof = parsed.data;
    if (Math.abs(Date.now() - proof.timestamp) > 30_000)
      return reply.code(401).send({ error: "Authorization rejected" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const endpoint = (
        await client.query<{ public_key: Buffer }>(
          `SELECT e.public_key FROM machines m JOIN signin_endpoints e ON e.machine_id=m.id
        WHERE m.id=$1 AND m.revoked_at IS NULL AND e.enabled FOR UPDATE OF m,e`,
          [proof.machineId],
        )
      ).rows[0];
      if (
        !endpoint ||
        !validSignature(
          endpoint.public_key,
          signinLeaseProofMessage(proof),
          proof.signature,
        )
      ) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Authorization rejected" });
      }
      if (!(await nonce(client, proof.machineId, proof.nonce))) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Authorization rejected" });
      }
      const lease = (
        await client.query<{
          remaining: number;
          controller: string;
          person_key: string | null;
          idle_end: boolean;
          idle_minutes: number | null;
        }>(
          `SELECT
        GREATEST(0,FLOOR(EXTRACT(epoch FROM (LEAST(s.expires_at,s.deadline,b.expires_at,e.last_seen_at+interval '15 seconds')-now()))*1000))::int AS remaining,
        (SELECT email FROM accounts WHERE id=s.account_id) AS controller,
        CASE WHEN m.account_id<>s.account_id THEN b.viewer_key END AS person_key,
        m.idle_end,m.idle_minutes
        ${leaseJoins} WHERE s.id=$1 AND s.machine_id=$2 AND s.instance_id=$3 AND s.console_session_id=$4 AND ${liveLease}`,
          [
            proof.leaseId,
            proof.machineId,
            proof.instanceId,
            proof.consoleSessionId,
          ],
        )
      ).rows[0];
      // Commit even a refused fresh proof so its nonce cannot be replayed after a state change.
      await client.query("COMMIT");
      if (!lease || lease.remaining <= 0)
        return reply.code(403).send({ error: "Sign-in lease unavailable" });
      return {
        scope: "windows:sign-in",
        id: proof.leaseId,
        instanceId: proof.instanceId,
        consoleSessionId: proof.consoleSessionId,
        remainingMillis: lease.remaining,
        controller: lease.controller,
        // Not the owner: the computer accepts this one browser and only if it approved it for a person (ADR 0097).
        ...(lease.person_key !== null ? { personKey: lease.person_key } : {}),
        // Only for a computer that knows the field: an older one refuses a reply with anything new in it.
        ...(lease.idle_end ? { idleMinutes: lease.idle_minutes } : {}),
        files: false,
        clipboard: false,
        audio: false,
        recording: false,
        automation: false,
      };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });
  return { ...signaling, mediaEnabled };
}
