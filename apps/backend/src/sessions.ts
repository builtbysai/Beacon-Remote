import { createHash, createHmac, randomBytes, randomUUID } from "node:crypto";
import websocket from "@fastify/websocket";
import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import type { Pool, PoolClient } from "pg";
import type { WebSocket } from "ws";
import { z } from "zod";
import type { Fresh } from "./fresh.js";
import type { Tell } from "./account-notices.js";
import type { Config } from "./config.js";
import { viewerPolling } from "./machine-polling.js";
import {
  ALL_DISPLAYS,
  canShowAllDisplays,
  displayInfo,
  type DisplayInfo,
  hostProofWire,
  sessionPermissionSignal,
  supportCode,
  viewerKeyWire,
  viewerProofWire,
  personTool,
  personTools,
} from "../../../packages/protocol/src/index.js";
import { relayCredentials, relayExpiry, stunServers } from "./relay.js";
import { interactiveReadySql } from "./machine-readiness.js";
import { signinLeaseJoins, signinLiveHandoff } from "./signin-shared.js";
import { SessionPermissionRequests } from "./session-permissions.js";

type Session = {
  id: string;
  account_id: string;
  machine_id: string;
  source: "desktop" | "synthetic";
  capability: "desktop:view" | "desktop:control";
  expires_at: Date | null;
  created_at: Date;
  status: string;
  approval: "local" | "policy";
  policy_version: number | null;
  display_id: string | null;
  relationship_id: string | null;
  tools: string[] | null;
  host_instance_id: string | null;
  host_console_session_id: number | string | null;
  handoff_browser_token_hash: string | null;
  driving: boolean;
  viewer_key: string | null;
};
type Role = "viewer" | "machine";
type Authorization = { session: Session; role: Role; request: FastifyRequest };
type Entry = {
  permissions: SessionPermissionRequests;
  viewer?: WebSocket;
  machine?: WebSocket;
  timer?: ReturnType<typeof setInterval>;
  closed: boolean;
  serial: Promise<void>;
  frames: number;
  frameWindow: number;
  pendingFrames: number;
  resumable?: boolean;
  // Control was asked for and not allowed: a viewer that comes back is told so again.
  watching?: boolean;
  // The host said that it comes back to this same session after losing its connection.
  reattaches?: boolean;
  // Its next run cannot take the session over; without its process the session is over.
  sameRunOnly?: boolean;
  // The app that served this session was started again: its next run is offered the session, and says anew
  // whether it accepts it (ADR 0086).
  handOver?: "offered" | "attached";
  // When it was handed over lately, so an app that keeps failing on this session is not given it forever.
  handedOver?: number[];
  viewerRequest?: FastifyRequest;
  viewerTokenHash?: string;
  detachedUntil?: number;
  // When the attached viewer last answered or said something. A lost network or power cut sends no close.
  viewerHeardAt?: number;
  viewerPingedAt?: number;
  // Set while an unattended host's connection is lost; it may re-attach once until this deadline.
  machineDetachedUntil?: number;
  relayRefreshAt?: number;
  // When the computer or phone last asked to renew its lease. Hosts ask about once a second while
  // sharing, so a long silence means the connection died without closing (Wi-Fi lost, battery pulled).
  machineRenewedAt?: number;
  // How long a session waits for its viewer to come back after the connection drops.
  reconnectMs: number;
  generation: number;
  // performance.now() when this session's first peer joined; bounds the wait for the first viewer.
  createdAt: number;
  // True once any viewer has attached; after that a missing viewer follows the reconnect rules.
  viewerEverAttached?: boolean;
  // Messages from the host that arrived before the first viewer attached (an unattended phone is faster
  // than the browser). Bounded; delivered in order when the viewer joins.
  toViewerQueue?: Record<string, unknown>[];
};
// Attended sessions wait two minutes, trusted ones five (ADR 0021). Capture and input stay
// stopped while nobody is attached, and nothing in this window can revive an ended session.
const RECONNECT_ATTENDED_MS = 120_000;
// Peers replaced within one session (each reconnect is one). Generous: a long session on a poor
// network reconnects often, and each one is bounded by the lease and the reconnect window.
const MAX_GENERATIONS = 1024;
// A sharing host that has asked for a lease and then goes quiet this long is gone; end the session
// so the viewer is told instead of waiting out its reconnect window.
const MACHINE_SILENCE_MS = 15_000;
// The server asks an attached viewer this often whether it is still there.
const VIEWER_PING_MS = 4_000;
// A viewer quiet for this long may be replaced by its own account's next request. Nothing else changes: a slow line
// that comes back keeps its session as long as nobody asked for a new one.
export const VIEWER_SILENCE_MS = 12_000;
// True once a host that had been renewing its lease has been quiet longer than the allowance.
export function machineSilent(renewedAt: number | undefined, now: number) {
  return renewedAt !== undefined && now - renewedAt > MACHINE_SILENCE_MS;
}
// An unattended phone starts sharing as soon as the request reaches it and renews its lease about a
// second later, while the browser may still be opening its own signaling socket. Until the viewer's
// first attach, give it this long before treating the missing viewer as a reason to end the session.
const VIEWER_ATTACH_GRACE_MS = 10_000;
// True while a session whose viewer has never attached is still inside its first-attach allowance.
export function viewerAttachGraceOpen(createdAt: number, now: number) {
  return now - createdAt <= VIEWER_ATTACH_GRACE_MS;
}
// An unattended host whose own connection drops may re-attach this long before the session ends.
// Capture and input stay stopped while it is detached (ADR 0086).
const HOST_RECONNECT_MS = 120_000;
// A computer's program that hung up without a word has either crashed or lost its line. A lost line is found again within
// seconds, and nobody should wait two minutes for a crashed one. A line that fell silent gets the full time.
const HOST_HUNG_UP_MS = 15_000;
// An app that starts again this often within this time is failing, not returning.
const MAX_HAND_OVERS = 3;
const HAND_OVER_SPAN_MS = 60_000;
// True while a detached host is still inside its re-attach window.
// A dead network sends no close. A host that said it returns and has gone quiet is treated as detached and given the
// re-attach window, also in a session a person allowed: that Allow lasts until the session ends. Any other session ends.
export function silentHostShouldDetach(
  state: {
    machineDetachedUntil: number | undefined;
    machineRenewedAt: number | undefined;
    reattaches: boolean | undefined;
  },
  now: number,
) {
  return (
    state.machineDetachedUntil === undefined &&
    state.reattaches === true &&
    machineSilent(state.machineRenewedAt, now)
  );
}
export function hostReconnectOpen(
  detachedUntil: number | undefined,
  now: number,
) {
  return detachedUntil !== undefined && now < detachedUntil;
}
// A computer can be shared with a bounded number of helpers at once.
const MAX_HELPERS_PER_MACHINE = 20;
const RECONNECT_TRUSTED_MS = 300_000;
const digest = (token: string) =>
  createHash("sha256").update(token).digest("hex");
const params = z.object({ id: z.uuid() });
const signal = z.discriminatedUnion("type", [
  ...sessionPermissionSignal.options,
  z
    .object({
      type: z.literal("retry"),
      generation: z.number().int().min(0).max(MAX_GENERATIONS),
    })
    .strict(),
  z
    .object({
      type: z.literal("offer"),
      sdp: z.string().min(1).max(32768),
      generation: z.number().int().min(0).max(MAX_GENERATIONS).optional(),
      // Public proof of who made this offer, relayed unchanged (ADR 0061).
      peer: hostProofWire.optional(),
    })
    .strict(),
  z
    .object({
      type: z.literal("answer"),
      sdp: z.string().min(1).max(32768),
      generation: z.number().int().min(0).max(MAX_GENERATIONS).optional(),
      // The browser's word for its own answer, relayed unchanged; the computer checks it (ADR 0112).
      peer: viewerProofWire.optional(),
    })
    .strict(),
  z
    .object({
      type: z.literal("candidate"),
      candidate: z.string().max(2048),
      sdpMid: z.string().max(32).nullable(),
      sdpMLineIndex: z.number().int().min(0).max(16).nullable(),
      generation: z.number().int().min(0).max(MAX_GENERATIONS).optional(),
    })
    .strict(),
  z
    .object({
      type: z.literal("consent"),
      accepted: z.boolean(),
      resumable: z.boolean().optional(),
      // The host returns to this session by itself after losing its connection. Left out: it does not.
      reattaches: z.boolean().optional(),
      // Only the process that asked returns; the app's next run knows nothing of the session (Windows and Linux).
      sameRunOnly: z.boolean().optional(),
      // False when the person at the computer approved viewing but not the control that was asked for.
      control: z.boolean().optional(),
    })
    .strict(),
  // The person at the computer paused or resumed sharing, or Windows asks them for an administrator (`prompt`); the
  // viewer is told so it can say why the picture stopped.
  z
    .object({
      type: z.literal("paused"),
      paused: z.boolean(),
      prompt: z.boolean().optional(),
    })
    .strict(),
  z
    .object({
      type: z.literal("renew"),
      nonce: z.string().regex(/^[0-9]{1,20}$/),
    })
    .strict(),
  z.object({ type: z.literal("stop") }).strict(),
]);

// Signaling peers and consent leases belong to one process. A restarted backend
// cannot recover them from persisted status, even when the grant has time left.
// Run once at process startup, before listening, with the prior backend stopped.
export async function endInterruptedSessions(pool: Pool) {
  await pool.query(`WITH interrupted AS (
    UPDATE view_sessions SET status='ended'
    WHERE status IN ('requested','connecting','active')
    RETURNING account_id,machine_id,capability
  ), signin_interrupted AS (
    UPDATE signin_leases SET ended_at=COALESCE(ended_at,now()),ended_reason='interrupted',handoff_expires_at=NULL WHERE ended_at IS NULL OR handoff_expires_at IS NOT NULL
    RETURNING account_id,machine_id
  )
  INSERT INTO audit_events(account_id,machine_id,action)
  SELECT account_id,machine_id,CASE WHEN capability='desktop:control' THEN 'desktop.control.interrupted:backend-restart' ELSE 'desktop.view.interrupted:backend-restart' END
  FROM interrupted
  UNION ALL SELECT account_id,machine_id,'signin.lease.interrupted:backend-restart' FROM signin_interrupted`);
}

export async function registerSessions(
  app: FastifyInstance,
  pool: Pool,
  config: Config,
  owner: (request: FastifyRequest) => Promise<string | null>,
  guests?: {
    create(client: PoolClient): Promise<{ account: string; token: string }>;
    setCookie(reply: FastifyReply, token: string): void;
  },
  tell: Tell = async () => undefined,
  /** Reaches a phone whose app may be asleep. */
  push: (machineId: string) => void = () => undefined,
  /** Whether this browser signed in recently: remembered support is lasting access and needs it. */
  fresh: Fresh = async () => false,
) {
  await app.register(websocket, {
    options: { maxPayload: 65536, perMessageDeflate: false },
  });
  const entries = new Map<string, Entry>();
  const authorized = new WeakMap<FastifyRequest, Authorization>();
  const enabled = Boolean(config.SESSION_SECRET);
  // What keeps a session alive (ADR 0021): it has not passed its absolute cap, an unanswered
  // request is under two minutes old, and, for a policy session, the computer's policy still
  // allows what was granted. Sign-in and revocation are re-checked on every lease renewal.
  function liveDuration(alias: string, seconds = 0) {
    const host = `(${alias}.host_instance_id IS NULL OR EXISTS (SELECT 1 FROM machines m WHERE m.id=${alias}.machine_id AND m.host_instance_id=${alias}.host_instance_id AND m.host_console_session_id=${alias}.host_console_session_id AND ${interactiveReadySql}))
      AND (${alias}.handoff_browser_token_hash IS NULL OR EXISTS (SELECT 1 FROM browser_sessions hb WHERE hb.token_hash=${alias}.handoff_browser_token_hash AND hb.expires_at>now()))`;
    return `(${host} AND ${alias}.expires_at>now()+interval '${seconds} seconds' AND (${alias}.status='active' OR ${alias}.created_at>now()-interval '120 seconds') AND (${alias}.approval='local' OR EXISTS (SELECT 1 FROM machine_access pa WHERE pa.machine_id=${alias}.machine_id AND pa.version=${alias}.policy_version AND CASE WHEN ${alias}.relationship_id IS NULL THEN pa.mode='trusted' AND (${alias}.capability<>'desktop:control' OR pa.allow_control) ELSE pa.helpers_unattended='control' OR (pa.helpers_unattended='view' AND ${alias}.capability='desktop:view') END))) AND (${alias}.relationship_id IS NULL OR EXISTS (SELECT 1 FROM support_relationships rr WHERE rr.id=${alias}.relationship_id AND rr.revoked_at IS NULL AND rr.expires_at>now()))`;
  }
  // Clients are told 0, meaning no fixed expiry: the cap is enforced here and the lease is the clock.
  const expiryMillis = () => 0;
  const controlEnabled = enabled && config.CONTROL_ENABLED === "true";
  const reconnectSeconds = (session: Session) =>
    config.RECONNECT_WINDOW_SECONDS ??
    (session.approval === "policy"
      ? RECONNECT_TRUSTED_MS / 1000
      : RECONNECT_ATTENDED_MS / 1000);
  let closing = false;
  const waiters = new Map<string, () => void>();
  function wake(machineId: string) {
    waiters.get(machineId)?.();
  }
  function waitForRequest(machineId: string, signal?: AbortSignal) {
    // One bounded waiter per authenticated machine, outside the database pool.
    wake(machineId);
    let resolve!: () => void;
    const promise = new Promise<void>((done) => {
      resolve = done;
    });
    const finish = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", finish);
      if (waiters.get(machineId) === finish) waiters.delete(machineId);
      resolve();
    };
    const timer = setTimeout(finish, 15000);
    waiters.set(machineId, finish);
    signal?.addEventListener("abort", finish, { once: true });
    if (signal?.aborted) finish();
    return { promise, finish };
  }
  app.addHook("preClose", async () => {
    closing = true;
    for (const finish of [...waiters.values()]) finish();
  });
  app.get("/api/sessions", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const query = z
      .object({ machineId: z.uuid().optional() })
      .strict()
      .safeParse(request.query);
    if (!query.success)
      return reply.code(400).send({ error: "Invalid session filter" });
    if (!enabled) return { available: false, sessions: [] };
    const result = await pool.query(
      `SELECT s.id, m.name AS "machineName", s.machine_id AS "machineId", m.phone, s.ended_at AS "endedAt", s.source, s.capability,
       CASE WHEN NOT ${liveDuration("s")} AND s.status IN ('requested','connecting','active') THEN 'expired' ELSE s.status END AS status,
       s.created_at AS "createdAt", s.expires_at AS "expiresAt",
       CASE WHEN s.account_id<>$1 THEN (SELECT CASE WHEN guest_expires_at IS NOT NULL THEN 'Guest helper (no account)' ELSE email END FROM accounts WHERE id=s.account_id) END AS "controller",
       (SELECT jsonb_build_object(
          'samples', count(*),
          'route', mode() WITHIN GROUP (ORDER BY q.route),
          'height', max(q.height),
          'fps', round(avg(q.fps)::numeric,0),
          'rttMs', round(avg(q.rtt_ms)::numeric,0),
          'rttP95Ms', round((percentile_cont(0.95) WITHIN GROUP (ORDER BY q.rtt_ms))::numeric,0),
          'lossPct', round(avg(q.loss_pct)::numeric,1))
        FROM session_quality q WHERE q.session_id=s.id HAVING count(*)>0) AS "quality"
       FROM view_sessions s JOIN machines m ON m.id=s.machine_id
       WHERE (s.account_id=$1 OR m.account_id=$1) AND ($2::uuid IS NULL OR s.machine_id=$2)
       ORDER BY s.created_at DESC,s.id LIMIT 100`,
      [account, query.data.machineId ?? null],
    );
    // Connections to the owner's own computers without asking there run on a sign-in lease.
    const connections = await pool.query(
      `SELECT c.id, m.name AS "machineName", c.machine_id AS "machineId", m.phone, 'desktop' AS source, 'desktop:control' AS capability,
       CASE WHEN l.id IS NULL THEN 'ended' ELSE 'active' END AS status,
       c.created_at AS "createdAt", NULL AS "expiresAt", c.ended_at AS "endedAt", true AS direct,
       CASE WHEN c.account_id<>$1 THEN (SELECT email FROM accounts WHERE id=c.account_id) END AS "controller"
       FROM connections c JOIN machines m ON m.id=c.machine_id
       LEFT JOIN signin_leases l ON l.id=c.lease_id AND l.ended_at IS NULL AND l.expires_at>now()
       WHERE (c.account_id=$1 OR m.account_id=$1) AND ($2::uuid IS NULL OR c.machine_id=$2)
       ORDER BY c.created_at DESC,c.id LIMIT 100`,
      [account, query.data.machineId ?? null],
    );
    const sessions = [...result.rows, ...connections.rows]
      .sort((a, b) => b.createdAt.getTime() - a.createdAt.getTime())
      .slice(0, 100);
    return { available: true, sessions };
  });
  // The viewer reports a few measured numbers every so often while a session runs. Only the session's own
  // viewer may add them, at most one sample every eight seconds and a bounded number per session.
  app.post(
    "/api/sessions/:id/quality",
    { config: { rateLimit: { max: 20, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const path = z.object({ id: z.uuid() }).safeParse(request.params);
      const sample = z
        .object({
          route: z.enum(["Direct", "Relayed", "Unavailable"]),
          height: z.number().int().min(0).max(4320).nullable(),
          fps: z.number().min(0).max(240).nullable(),
          rttMs: z.number().min(0).max(60000).nullable(),
          lossPct: z.number().min(0).max(100).nullable(),
        })
        .strict()
        .safeParse(request.body);
      if (!path.success || !sample.success)
        return reply.code(400).send({ error: "Invalid sample" });
      const inserted = await pool.query(
        `INSERT INTO session_quality(session_id,route,height,fps,rtt_ms,loss_pct)
         SELECT s.id,$3,$4,$5,$6,$7 FROM view_sessions s
         WHERE s.id=$1 AND s.account_id=$2 AND s.status IN ('connecting','active')
           AND NOT EXISTS (SELECT 1 FROM session_quality q WHERE q.session_id=s.id AND q.sampled_at>now()-interval '8 seconds')
           AND (SELECT count(*) FROM session_quality q WHERE q.session_id=s.id)<600`,
        [
          path.data.id,
          account,
          sample.data.route,
          sample.data.height,
          sample.data.fps,
          sample.data.rttMs,
          sample.data.lossPct,
        ],
      );
      return reply.code(inserted.rowCount ? 204 : 202).send();
    },
  );
  const iceServers = stunServers(config);
  const iceTransportPolicy = config.ICE_TRANSPORT_POLICY ?? "all";
  // The browser is its own relay user: a computer with many network adapters takes every place one user has.
  // `browser`: only replies that go to a browser viewer may carry the TCP/TLS relay list; computers get UDP only.
  function sessionIce(session: Session, variant?: string, browser = false) {
    if (!config.TURN_URLS || !config.TURN_SECRET) return iceServers;
    const relay = relayCredentials(
      config,
      session.id,
      relayExpiry(session.expires_at ?? new Date(0)),
      variant ?? (browser ? "viewer" : undefined),
    );
    const credentials = {
      username: relay.username,
      credential: relay.credential,
    };
    return [
      ...iceServers,
      { urls: relay.urls, ...credentials },
      ...(browser && config.TURN_BROWSER_URLS
        ? [{ urls: config.TURN_BROWSER_URLS, ...credentials }]
        : []),
    ];
  }
  function token(session: Session) {
    if (!config.SESSION_SECRET) throw new Error("View sessions disabled");
    return createHmac("sha256", Buffer.from(config.SESSION_SECRET, "hex"))
      .update(
        `beacon-remote:view:v1\n${session.id}\n${session.machine_id}\n${session.source}\n${expiryMillis()}${session.capability === "desktop:control" ? "\ndesktop:control" : ""}`,
      )
      .digest("base64url");
  }
  function send(socket: WebSocket | undefined, body: unknown) {
    if (socket?.readyState === 1) {
      if (socket.bufferedAmount > 131072) {
        socket.terminate();
        return;
      }
      socket.send(JSON.stringify(body));
    }
  }
  const browserHash = (request: FastifyRequest) =>
    digest(request.cookies.remote_session ?? "");
  // Host to viewer. Before the first viewer has ever attached the message is kept (up to a few) instead
  // of being lost; after that a missing viewer follows the normal reconnect rules.
  function toViewer(entry: Entry, body: Record<string, unknown>) {
    if (entry.viewer) {
      send(entry.viewer, body);
      return;
    }
    if (entry.viewerEverAttached) return;
    const queue = (entry.toViewerQueue ??= []);
    if (queue.length < 32) queue.push(body);
  }
  function detachViewer(entry: Entry, socket: WebSocket) {
    if (entry.closed || entry.viewer !== socket) return;
    entry.viewer = undefined;
    entry.detachedUntil = performance.now() + entry.reconnectMs;
    entry.permissions.detach();
    send(entry.machine, { type: "viewer-detached" });
  }
  function detachHost(entry: Entry, wait = HOST_RECONNECT_MS) {
    entry.machine = undefined;
    entry.machineDetachedUntil = performance.now() + wait;
    entry.permissions.detach();
    if (entry.handOver) entry.handOver = "offered";
    send(entry.viewer, { type: "host-away" });
  }
  // Endings still being written: the server closes only after them.
  const endings = new Set<Promise<void>>();
  function finish(id: string, status: "ended" | "denied" = "ended") {
    const ending = end(id, status);
    endings.add(ending);
    return ending.finally(() => endings.delete(ending));
  }
  async function end(id: string, status: "ended" | "denied") {
    const entry = entries.get(id);
    if (entry?.closed) return;
    // Diagnostic: record which check ended a live session (the nearest callers) and the socket states.
    app.log.warn(
      {
        session: id,
        status,
        callers: (new Error().stack ?? "")
          .split("\n")
          .slice(2, 4)
          .map((line) => line.trim())
          .join(" | "),
        viewerState: entry?.viewer?.readyState ?? null,
        machineState: entry?.machine?.readyState ?? null,
        machineSilentMs:
          entry && entry.machineRenewedAt !== undefined
            ? Math.round(performance.now() - entry.machineRenewedAt)
            : null,
      },
      "live session ended",
    );
    if (entry) {
      entry.closed = true;
      clearInterval(entry.timer);
      entry.permissions.detach();
    }
    try {
      await pool.query(
        // Someone who was connected has left: the activity of that person and of the computer's owner says so.
        `WITH was AS (
          SELECT id,status FROM view_sessions WHERE id=$1 AND status IN ('requested','connecting','active') FOR UPDATE
        ), ended AS (
          UPDATE view_sessions s SET status=$2 FROM was WHERE s.id=was.id
          RETURNING s.account_id,s.machine_id,was.status AS before
        )
        INSERT INTO audit_events(account_id,machine_id,action,actor_account_id)
        SELECT account_id,machine_id,'desktop.left',NULL::uuid FROM ended WHERE before='active'
        UNION ALL
        SELECT m.account_id,m.id,'desktop.left',e.account_id FROM ended e JOIN machines m ON m.id=e.machine_id
        WHERE e.before='active' AND m.account_id<>e.account_id`,
        [id, status],
      );
    } finally {
      if (entry) {
        send(entry.viewer, { type: "ended", reason: status });
        entry.viewer?.close(1000);
        entry.machine?.close(1000);
        // A stalled peer must not retain socket buffers for ws's 30-second default.
        const closing = [entry.viewer, entry.machine];
        const timeout = setTimeout(() => {
          for (const socket of closing) {
            if (socket && socket.readyState !== 3) socket.terminate();
          }
        }, 1000);
        timeout.unref();
        entries.delete(id);
      }
    }
  }

  app.get("/api/media/config", async (request, reply) => {
    if (!(await owner(request)))
      return reply.code(401).send({ error: "Sign in required" });
    return {
      enabled,
      controlEnabled,
      iceServers,
      capability: "desktop:view",
      maxSeconds: null,
    };
  });
  // Creates the session row inside the caller's transaction (machine already locked and checked).
  // A support session never relies on the computer's trusted-access policy: it always needs the
  // local Allow, because that policy is about the owner's own account.
  async function openSession(
    client: PoolClient,
    input: {
      account: string;
      machineId: string;
      source: "desktop" | "synthetic";
      capability: "desktop:view" | "desktop:control";
      displayId: string | null;
      support: boolean;
      relationshipId?: string;
      tools?: string[] | null;
      hostContext?: { instanceId: string; consoleSessionId: number };
      handoffBrowser?: string;
      viewerKey?: string;
    },
  ): Promise<{ session: Session; replaced: string[] } | "busy"> {
    // A browser removed on the web is never named to the computer again, even if it kept its key:
    // the computer then treats it as a browser it does not know and asks.
    if (input.viewerKey) {
      const removed = await client.query(
        "SELECT 1 FROM viewer_browsers WHERE account_id=$1 AND viewer_key=$2 AND removed_at IS NOT NULL",
        [input.account, input.viewerKey],
      );
      if (removed.rowCount) input = { ...input, viewerKey: undefined };
    }
    await client.query(
      `UPDATE view_sessions s SET status='ended' WHERE machine_id=$1 AND NOT ${liveDuration("s")} AND status IN ('requested','connecting','active')`,
      [input.machineId],
    );
    const live = await client.query<{
      id: string;
      account_id: string;
      driving: boolean;
    }>(
      "SELECT id,account_id,driving FROM view_sessions WHERE machine_id=$1 AND status IN ('requested','connecting','active')",
      [input.machineId],
    );
    // A session whose viewer has gone keeps its place for the reconnect window. The account that
    // owns it may already stop it, so its own fresh request ends it instead of waiting. A viewer
    // that still answers, or anyone else's session, is never displaced.
    const replaced = live.rows
      .filter(
        (row) =>
          row.account_id === input.account &&
          input.handoffBrowser === undefined &&
          abandoned(row.id),
      )
      .map((row) => row.id);
    const others = live.rows.filter((row) => !replaced.includes(row.id));
    const signin = await client.query(
      "SELECT 1 FROM signin_leases WHERE machine_id=$1 AND ended_at IS NULL AND expires_at>now()",
      [input.machineId],
    );
    const leased = Boolean(signin.rowCount);
    // Several people may be connected if the computer can serve them (ADR 0076). The caller holds the computer's
    // row lock, so two requests cannot both take the last place or both become the driver.
    const limit = (
      await client.query<{ viewer_limit: number }>(
        "SELECT viewer_limit FROM machines WHERE id=$1",
        [input.machineId],
      )
    ).rows[0]!.viewer_limit;
    const present = others.length + (leased ? 1 : 0);
    if (present && (present >= limit || input.handoffBrowser !== undefined))
      return "busy";
    const driving =
      input.capability === "desktop:control" &&
      !leased &&
      !others.some((row) => row.driving);
    if (replaced.length)
      await client.query(
        "UPDATE view_sessions SET status='ended' WHERE id=ANY($1::uuid[])",
        [replaced],
      );
    // Trusted personal access skips the local Allow only when the computer itself said so, for
    // the desktop, and (for control) only when it allowed control.
    const access = await client.query<{
      mode: string;
      allow_control: boolean;
      version: number;
      helpers_unattended: string;
    }>(
      "SELECT mode,allow_control,version,helpers_unattended FROM machine_access WHERE machine_id=$1",
      [input.machineId],
    );
    const policy = access.rows[0];
    // A one-time support code always needs the local Allow. A remembered helper skips it only when
    // the computer itself said so, at a level that covers what was asked.
    const byPolicy =
      input.source === "desktop" &&
      (input.relationshipId
        ? policy?.helpers_unattended === "control" ||
          (policy?.helpers_unattended === "view" &&
            input.capability === "desktop:view")
        : !input.support &&
          policy?.mode === "trusted" &&
          (input.capability === "desktop:view" || policy.allow_control));
    const session: Session = {
      id: randomUUID(),
      account_id: input.account,
      machine_id: input.machineId,
      source: input.source,
      capability: input.capability,
      expires_at: new Date(
        Date.now() + (config.SESSION_MAX_HOURS ?? 12) * 3_600_000,
      ),
      created_at: new Date(),
      status: "requested",
      approval: byPolicy ? "policy" : "local",
      policy_version: byPolicy ? policy!.version : null,
      display_id: input.displayId,
      relationship_id: input.relationshipId ?? null,
      tools: input.tools ?? null,
      host_instance_id: input.hostContext?.instanceId ?? null,
      host_console_session_id: input.hostContext?.consoleSessionId ?? null,
      handoff_browser_token_hash: input.handoffBrowser ?? null,
      driving,
      viewer_key: input.viewerKey ?? null,
    };
    await client.query(
      "INSERT INTO view_sessions(id,account_id,machine_id,source,token_hash,expires_at,status,capability,approval,policy_version,display_id,relationship_id,host_instance_id,host_console_session_id,handoff_browser_token_hash,driving,tools,viewer_key) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)",
      [
        session.id,
        input.account,
        session.machine_id,
        session.source,
        digest(token(session)),
        session.expires_at,
        session.status,
        session.capability,
        session.approval,
        session.policy_version,
        session.display_id,
        session.relationship_id,
        session.host_instance_id,
        session.host_console_session_id,
        session.handoff_browser_token_hash,
        session.driving,
        session.tools,
        session.viewer_key,
      ],
    );
    const action = `${session.capability === "desktop:control" ? "desktop.control" : "desktop.view"}.requested:${session.source}`;
    await client.query(
      "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
      [input.account, session.machine_id, action],
    );
    // The computer's owner sees a helper's or team member's request in their own activity, with who made it.
    await client.query(
      `INSERT INTO audit_events(account_id,machine_id,action,actor_account_id)
       SELECT m.account_id,m.id,$2,$3 FROM machines m WHERE m.id=$1 AND m.account_id<>$3`,
      [session.machine_id, action, input.account],
    );
    return { session, replaced };
  }
  function abandoned(id: string) {
    const entry = entries.get(id);
    return (
      entry !== undefined &&
      !entry.closed &&
      (entry.viewer
        ? performance.now() - (entry.viewerHeardAt ?? 0) >= VIEWER_SILENCE_MS
        : entry.detachedUntil !== undefined)
    );
  }
  // Called once the replacement is committed, and before the computer is told about it.
  async function endReplaced(ids: string[]) {
    for (const id of ids) await finish(id);
  }
  app.post(
    "/api/machines/:id/sessions",
    { config: { rateLimit: { max: 4, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      if (!enabled)
        return reply.code(503).send({ error: "View sessions disabled" });
      const parsed = params.safeParse(request.params);
      const body = z
        .object({
          source: z.enum(["desktop", "synthetic"]),
          capability: z
            .enum(["desktop:view", "desktop:control"])
            .default("desktop:view"),
          displayId: z
            .union([displayInfo.shape.id, z.literal(ALL_DISPLAYS)])
            .optional(),
          // Automatic restart recovery must never fall back to a local Allow prompt.
          requirePolicy: z.boolean().default(false),
          signinLeaseId: z.uuid().optional(),
          viewerKey: viewerKeyWire.optional(),
          hostContext: z
            .object({
              instanceId: z.uuid(),
              consoleSessionId: z.number().int().min(1).max(0xfffffffe),
            })
            .strict()
            .optional(),
        })
        .strict()
        .safeParse(request.body);
      if (!parsed.success || !body.success)
        return reply.code(400).send({ error: "Invalid session" });
      if (
        body.data.hostContext &&
        (body.data.source !== "desktop" || !body.data.requirePolicy)
      )
        return reply.code(400).send({
          error: "A host-bound session requires fresh desktop policy",
        });
      if (
        body.data.capability === "desktop:control" &&
        (!controlEnabled || body.data.source !== "desktop")
      )
        return reply.code(403).send({ error: "Control unavailable" });
      if (
        body.data.signinLeaseId &&
        (!body.data.hostContext ||
          !body.data.requirePolicy ||
          body.data.source !== "desktop" ||
          body.data.capability !== "desktop:control")
      )
        return reply.code(400).send({ error: "Invalid handoff session" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const machine = await client.query(
          `SELECT m.id,m.displays,m.host_instance_id,m.host_console_session_id,(SELECT capability FROM support_links WHERE id=m.support_link_id) AS link_capability
           FROM machines m WHERE m.id=$1 AND m.account_id=$2 AND ${interactiveReadySql} FOR UPDATE OF m`,
          [parsed.data.id, account],
        );
        if (!machine.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(404).send({ error: "Computer unavailable" });
        }
        const context = body.data.hostContext;
        if (body.data.signinLeaseId) {
          const transition = await client.query(
            `SELECT s.id ${signinLeaseJoins} WHERE s.id=$1 AND s.machine_id=$2 AND s.account_id=$3
            AND s.browser_token_hash=$4 AND s.console_session_id=$5 AND ${signinLiveHandoff} FOR UPDATE OF s,e,b,p`,
            [
              body.data.signinLeaseId,
              parsed.data.id,
              account,
              browserHash(request),
              context!.consoleSessionId,
            ],
          );
          if (!transition.rowCount) {
            await client.query("ROLLBACK");
            return reply.code(409).send({ error: "Handoff unavailable" });
          }
        }
        if (
          context &&
          (machine.rows[0].host_instance_id !== context.instanceId ||
            Number(machine.rows[0].host_console_session_id) !==
              context.consoleSessionId)
        ) {
          await client.query("ROLLBACK");
          return reply.code(409).send({ error: "Desktop host changed" });
        }
        // A temporary support computer never goes beyond what its link offered.
        if (
          body.data.capability === "desktop:control" &&
          machine.rows[0].link_capability === "desktop:view"
        ) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Control unavailable" });
        }
        // Only a display the computer itself reported can be chosen.
        const known = machine.rows[0].displays as DisplayInfo[];
        if (
          body.data.displayId &&
          (body.data.source !== "desktop" ||
            (body.data.displayId === ALL_DISPLAYS
              ? !canShowAllDisplays(known)
              : !known.some((display) => display.id === body.data.displayId)))
        ) {
          await client.query("ROLLBACK");
          return reply.code(400).send({ error: "Unknown display" });
        }
        const opened = await openSession(client, {
          account,
          machineId: parsed.data.id,
          source: body.data.source,
          capability: body.data.capability,
          displayId: body.data.displayId ?? null,
          support: false,
          hostContext: context,
          handoffBrowser: body.data.signinLeaseId
            ? browserHash(request)
            : undefined,
          viewerKey: body.data.viewerKey,
        });
        if (opened === "busy") {
          await client.query("ROLLBACK");
          return reply
            .code(409)
            .send({ error: "A view session is already active" });
        }
        const { session } = opened;
        if (body.data.requirePolicy && session.approval !== "policy") {
          await client.query("ROLLBACK");
          return reply
            .code(403)
            .send({ error: "Unattended permission changed" });
        }
        if (body.data.signinLeaseId) {
          await client.query(
            "UPDATE signin_leases SET handoff_session_id=$2,handoff_expires_at=NULL WHERE id=$1",
            [body.data.signinLeaseId, session.id],
          );
          await client.query(
            "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'signin.handoff.connected')",
            [account, parsed.data.id],
          );
        }
        await client.query("COMMIT");
        await endReplaced(opened.replaced);
        wake(session.machine_id);
        push(session.machine_id);
        return {
          id: session.id,
          machineId: session.machine_id,
          source: session.source,
          capability: session.capability,
          expiresAtMillis: expiryMillis(),
          approval: session.approval,
          reconnectSeconds: reconnectSeconds(session),
          iceServers: sessionIce(session, undefined, true),
          iceTransportPolicy,
        };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );
  // A helper redeems a one-time support code. The person at the computer still approves locally,
  // and nothing here leaves the helper with standing access to the computer.
  const claimSupport =
    (allowGuest: boolean) =>
    async (request: FastifyRequest, reply: FastifyReply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      // Without an account the helper becomes a temporary guest once the code is known to be good.
      let account = await owner(request);
      if (!account && !(allowGuest && guests))
        return reply.code(401).send({ error: "Sign in required" });
      if (!enabled)
        return reply.code(503).send({ error: "View sessions disabled" });
      const body = z
        .object({ code: supportCode })
        .strict()
        .safeParse(request.body);
      // Invalid, expired, used and unknown codes are indistinguishable.
      const unavailable = () =>
        reply.code(404).send({ error: "That support code did not work" });
      if (!body.success) return unavailable();
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const invitation = await client.query<{
          machine_id: string;
          capability: "desktop:view" | "desktop:control";
        }>(
          "SELECT machine_id,capability FROM support_invitations WHERE code_hash=$1 AND claimed_at IS NULL AND expires_at>now() FOR UPDATE",
          [digest(body.data.code)],
        );
        const found = invitation.rows[0];
        const machine = found
          ? await client.query<{ account_id: string; name: string }>(
              `SELECT m.account_id,m.name FROM machines m WHERE m.id=$1 AND ${interactiveReadySql} FOR UPDATE OF m`,
              [found.machine_id],
            )
          : null;
        if (!found || !machine?.rowCount) {
          await client.query("ROLLBACK");
          return unavailable();
        }
        if (found.capability === "desktop:control" && !controlEnabled) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Control unavailable" });
        }
        let guestToken: string | null = null;
        if (!account) {
          const guest = await guests!.create(client);
          account = guest.account;
          guestToken = guest.token;
        }
        const opened = await openSession(client, {
          account,
          machineId: found.machine_id,
          source: "desktop",
          capability: found.capability,
          displayId: null,
          support: true,
        });
        if (opened === "busy") {
          await client.query("ROLLBACK");
          return reply
            .code(409)
            .send({ error: "A view session is already active" });
        }
        await client.query(
          "UPDATE support_invitations SET claimed_at=now(),claimed_by=$2 WHERE code_hash=$1",
          [digest(body.data.code), account],
        );
        // The owner's activity shows who was invited, even though the helper owns the session.
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
          [
            machine.rows[0]!.account_id,
            found.machine_id,
            `support.invitation.claimed:${found.capability === "desktop:control" ? "control" : "view"}`,
          ],
        );
        await client.query("COMMIT");
        if (guestToken) guests!.setCookie(reply, guestToken);
        await endReplaced(opened.replaced);
        wake(opened.session.machine_id);
        push(opened.session.machine_id);
        return {
          id: opened.session.id,
          machineId: opened.session.machine_id,
          source: opened.session.source,
          capability: opened.session.capability,
          expiresAtMillis: expiryMillis(),
          approval: opened.session.approval,
          reconnectSeconds: reconnectSeconds(opened.session),
          iceServers: sessionIce(opened.session, undefined, true),
          iceTransportPolicy,
          machineName: machine.rows[0]!.name,
        };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    };
  const claimLimit = {
    config: { rateLimit: { max: 10, timeWindow: "1 minute" } },
  };
  app.post("/api/support/claim", claimLimit, claimSupport(false));
  // The same redemption for a helper with no account: they become a temporary guest (migration 012).
  app.post("/api/support/guest", claimLimit, claimSupport(true));
  // Remembered support (ADR 0024). The owner names an account; that account may then request
  // sessions on this computer until the expiry, and every session still needs the local Allow.
  const relationshipParams = z.object({ id: z.uuid() });
  app.post("/api/machines/:id/relationships", async (request, reply) => {
    if (request.headers.origin !== config.WEB_ORIGIN)
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = params.safeParse(request.params);
    const body = z
      .object({
        email: z.email().max(254),
        capability: z.enum(["desktop:view", "desktop:control"]),
        days: z.number().int().min(1).max(90),
        tools: z.array(personTool).max(7).nullable().optional(),
        mayRestart: z.boolean().default(false),
      })
      .strict()
      .safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid support access" });
    if (body.data.capability === "desktop:control" && !controlEnabled)
      return reply.code(403).send({ error: "Control unavailable" });
    if (!(await fresh(request)))
      return reply.code(403).send({ error: "Sign in again first" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const machine = await client.query<{ name: string }>(
        "SELECT name FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL FOR UPDATE",
        [path.data.id, account],
      );
      // Only a confirmed, non-guest account can be granted access: an unconfirmed address may have
      // been pre-registered by someone else, and the grant would survive the real owner confirming it.
      const helper = await client.query<{ id: string }>(
        "SELECT id FROM accounts WHERE lower(email)=lower($1) AND id<>$2 AND email_verified AND guest_expires_at IS NULL",
        [body.data.email, account],
      );
      if (!machine.rowCount || !helper.rowCount) {
        await client.query("ROLLBACK");
        return reply
          .code(404)
          .send({ error: "Could not share with that account" });
      }
      await client.query(
        "UPDATE support_relationships SET revoked_at=now() WHERE machine_id=$1 AND helper_account_id=$2 AND revoked_at IS NULL",
        [path.data.id, helper.rows[0]!.id],
      );
      const shared = await client.query(
        "SELECT count(*)::int AS n FROM support_relationships WHERE machine_id=$1 AND revoked_at IS NULL AND expires_at>now()",
        [path.data.id],
      );
      if (shared.rows[0].n >= MAX_HELPERS_PER_MACHINE) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Too many helpers" });
      }
      const id = randomUUID();
      const expiresAt = new Date(Date.now() + body.data.days * 86_400_000);
      await client.query(
        "INSERT INTO support_relationships(id,machine_id,helper_account_id,capability,expires_at,tools,may_restart) VALUES ($1,$2,$3,$4,$5,$6,$7)",
        [
          id,
          path.data.id,
          helper.rows[0]!.id,
          body.data.capability,
          expiresAt,
          personTools(body.data.tools),
          // Only someone who may control the computer can be allowed to restart it.
          body.data.mayRestart && body.data.capability === "desktop:control",
        ],
      );
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
        [
          account,
          path.data.id,
          `support.relationship.granted:${body.data.capability === "desktop:control" ? "control" : "view"}`,
        ],
      );
      await client.query("COMMIT");
      void tell(
        account,
        "helper-added",
        [
          body.data.email,
          `Can ${body.data.capability === "desktop:control" ? "see and control" : "see"} ${machine.rows[0]!.name}`,
        ],
        request,
      );
      return { id, expiresAtMillis: expiresAt.getTime() };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });
  app.get("/api/machines/:id/relationships", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = params.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid computer" });
    const result = await pool.query(
      `SELECT r.id,a.email AS "helperEmail",r.capability,r.tools,r.may_restart AS "mayRestart",r.may_admin AS "mayAdmin",(r.team_member_id IS NOT NULL) AS team,
              CASE WHEN r.team_member_id IS NULL THEN (extract(epoch FROM r.expires_at)*1000)::bigint END AS "expiresAtMillis"
       FROM support_relationships r JOIN accounts a ON a.id=r.helper_account_id
       JOIN machines m ON m.id=r.machine_id
       WHERE r.machine_id=$1 AND m.account_id=$2 AND r.revoked_at IS NULL AND r.expires_at>now()
       ORDER BY r.created_at`,
      [path.data.id, account],
    );
    return {
      administrator: config.PERSON_ADMINISTRATOR_ENABLED === "true",
      relationships: result.rows.map((row) => ({
        ...row,
        // Team shares have no expiry of their own.
        expiresAtMillis:
          row.expiresAtMillis === null ? null : Number(row.expiresAtMillis),
      })),
    };
  });
  app.post("/api/relationships/:id/revoke", async (request, reply) => {
    if (request.headers.origin !== config.WEB_ORIGIN)
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = relationshipParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid support access" });
    // A share that comes from the team is changed in the team settings, or it would simply return.
    const managed = await pool.query(
      `SELECT 1 FROM support_relationships r JOIN machines m ON m.id=r.machine_id
       WHERE r.id=$1 AND m.account_id=$2 AND r.revoked_at IS NULL AND r.team_member_id IS NOT NULL`,
      [path.data.id, account],
    );
    if (managed.rowCount)
      return reply.code(409).send({ error: "Managed by your team" });
    const revoked = await pool.query<{
      machine_id: string;
      name: string;
      helper: string | null;
    }>(
      `UPDATE support_relationships r SET revoked_at=now()
       FROM machines m WHERE r.id=$1 AND m.id=r.machine_id AND m.account_id=$2 AND r.revoked_at IS NULL
       RETURNING r.machine_id,m.name,(SELECT email FROM accounts WHERE id=r.helper_account_id) AS helper`,
      [path.data.id, account],
    );
    if (!revoked.rowCount)
      return reply.code(404).send({ error: "Support access unavailable" });
    void tell(
      account,
      "helper-removed",
      [revoked.rows[0]!.helper ?? "", revoked.rows[0]!.name].filter(Boolean),
      request,
    );
    await pool.query(
      "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'support.relationship.revoked')",
      [account, revoked.rows[0]!.machine_id],
    );
    // A session that relied on it ends now, not at its next renewal.
    const live = await pool.query<{ id: string }>(
      "SELECT id FROM view_sessions WHERE relationship_id=$1 AND status IN ('requested','connecting','active')",
      [path.data.id],
    );
    for (const row of live.rows) await finish(row.id);
    return { ok: true, ended: live.rowCount ?? 0 };
  });
  // What a helper can reach: computers whose owners named this account.
  app.get("/api/shared", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const result = await pool.query(
      `SELECT r.id,m.name AS "machineName",r.capability,oa.email AS "ownerEmail",(r.team_member_id IS NOT NULL) AS team,
              CASE WHEN r.team_member_id IS NULL THEN (extract(epoch FROM r.expires_at)*1000)::bigint END AS "expiresAtMillis",
              ${interactiveReadySql} AS online,
              CASE WHEN $2::boolean AND r.may_admin AND r.team_member_id IS NULL AND r.capability='desktop:control' AND r.tools IS NULL
                AND EXISTS (SELECT 1 FROM signin_endpoints e JOIN machine_access p ON p.machine_id=e.machine_id
                  WHERE e.machine_id=m.id AND e.enabled AND p.mode='trusted' AND p.allow_control)
                THEN jsonb_build_object('machineId',m.id,'identityKey',rtrim(translate(encode(m.public_key,'base64'),'+/','-_'),'='))
              END AS administrator
       FROM support_relationships r JOIN machines m ON m.id=r.machine_id JOIN accounts oa ON oa.id=m.account_id
       WHERE r.helper_account_id=$1 AND r.revoked_at IS NULL AND r.expires_at>now() AND m.revoked_at IS NULL
       ORDER BY r.created_at`,
      [account, config.PERSON_ADMINISTRATOR_ENABLED === "true"],
    );
    return {
      shared: result.rows.map((row) => ({
        ...row,
        expiresAtMillis:
          row.expiresAtMillis === null ? null : Number(row.expiresAtMillis),
      })),
    };
  });
  app.post(
    "/api/relationships/:id/sessions",
    { config: { rateLimit: { max: 4, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      if (!enabled)
        return reply.code(503).send({ error: "View sessions disabled" });
      const path = relationshipParams.safeParse(request.params);
      const body = z
        .object({
          capability: z
            .enum(["desktop:view", "desktop:control"])
            .default("desktop:view"),
          viewerKey: viewerKeyWire.optional(),
        })
        .strict()
        .safeParse(request.body ?? {});
      if (!path.success || !body.success)
        return reply.code(400).send({ error: "Invalid session" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const found = await client.query<{
          machine_id: string;
          capability: string;
          machine_name: string;
          tools: string[] | null;
          person_tools: boolean;
          may_restart: boolean;
        }>(
          `SELECT r.machine_id,r.capability,r.tools,r.may_restart,m.person_tools,m.name AS machine_name FROM support_relationships r
           JOIN machines m ON m.id=r.machine_id
           WHERE r.id=$1 AND r.helper_account_id=$2 AND r.revoked_at IS NULL AND r.expires_at>now()
             AND ${interactiveReadySql}
           FOR UPDATE OF m`,
          [path.data.id, account],
        );
        const relationship = found.rows[0];
        if (!relationship) {
          await client.query("ROLLBACK");
          return reply.code(404).send({ error: "Computer unavailable" });
        }
        // Control only if it was granted, and the server allows it.
        if (
          body.data.capability === "desktop:control" &&
          (relationship.capability !== "desktop:control" || !controlEnabled)
        ) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Control unavailable" });
        }
        // An older computer or a phone would ignore the owner's limit, so it gets no limited connection at all.
        if (relationship.tools && !relationship.person_tools) {
          await client.query("ROLLBACK");
          return reply
            .code(412)
            .send({ error: "The computer needs an update first" });
        }
        const opened = await openSession(client, {
          account,
          tools: relationship.tools,
          machineId: relationship.machine_id,
          source: "desktop",
          capability: body.data.capability,
          displayId: null,
          support: true,
          relationshipId: path.data.id,
          viewerKey: body.data.viewerKey,
        });
        if (opened === "busy") {
          await client.query("ROLLBACK");
          return reply
            .code(409)
            .send({ error: "A view session is already active" });
        }
        await client.query("COMMIT");
        await endReplaced(opened.replaced);
        wake(opened.session.machine_id);
        push(opened.session.machine_id);
        return {
          id: opened.session.id,
          machineId: opened.session.machine_id,
          source: opened.session.source,
          capability: opened.session.capability,
          expiresAtMillis: expiryMillis(),
          approval: opened.session.approval,
          reconnectSeconds: reconnectSeconds(opened.session),
          iceServers: sessionIce(opened.session, undefined, true),
          iceTransportPolicy,
          machineName: relationship.machine_name,
          mayRestart:
            relationship.may_restart &&
            opened.session.capability === "desktop:control",
        };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );
  app.post("/api/sessions/:id/stop", viewerPolling, async (request, reply) => {
    if (request.headers.origin !== config.WEB_ORIGIN)
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    const parsed = params.safeParse(request.params);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid session" });
    const session = await pool.query(
      "SELECT id FROM view_sessions WHERE id=$1 AND account_id=$2",
      [parsed.data.id, account],
    );
    if (!session.rowCount)
      return reply.code(404).send({ error: "Session unavailable" });
    await finish(parsed.data.id);
    return { ok: true };
  });

  // Only the original browser login can recover an ongoing local approval.
  // Nothing persisted here can revive an ended session or a restarted helper.
  app.post(
    "/api/sessions/:id/resume",
    viewerPolling,
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const parsed = params.safeParse(request.params);
      if (!enabled || !parsed.success)
        return reply.code(403).send({ error: "Session unavailable" });
      const entry = entries.get(parsed.data.id);
      // A half-open connection can look attached long after the network dropped. The same browser
      // login replaces it; any other login is refused below because the token hash differs.
      if (
        entry?.viewer &&
        entry.resumable &&
        !entry.closed &&
        entry.viewerTokenHash === browserHash(request)
      ) {
        const stale = entry.viewer;
        detachViewer(entry, stale);
        stale.terminate();
      }
      if (
        !entry?.resumable ||
        entry.closed ||
        // The viewer may come back while a phone is still re-attaching.
        (entry.machine?.readyState !== 1 &&
          !hostReconnectOpen(entry.machineDetachedUntil, performance.now())) ||
        entry.viewerTokenHash !== browserHash(request) ||
        !entry.detachedUntil ||
        performance.now() >= entry.detachedUntil
      )
        return reply.code(403).send({ error: "Session unavailable" });
      const result = await pool.query<Session>(
        `SELECT s.* FROM view_sessions s JOIN machines m ON m.id=s.machine_id WHERE s.id=$1 AND s.account_id=$2 AND s.status='active' AND ${liveDuration("s")} AND m.revoked_at IS NULL`,
        [parsed.data.id, account],
      );
      const session = result.rows[0];
      if (
        !session ||
        entry.closed ||
        entries.get(session.id) !== entry ||
        !entry.detachedUntil ||
        performance.now() >= entry.detachedUntil
      )
        return reply.code(403).send({ error: "Session unavailable" });
      return {
        id: session.id,
        machineId: session.machine_id,
        source: session.source,
        capability: session.capability,
        expiresAtMillis: expiryMillis(),
        reconnectSeconds: reconnectSeconds(session),
        iceServers: sessionIce(session, randomBytes(4).toString("hex"), true),
        iceTransportPolicy,
      };
    },
  );

  // Reissuance never extends the existing session or relay credential deadline.
  app.post(
    "/api/sessions/:id/relay",
    { config: { rateLimit: { max: 8, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (request.headers.origin !== config.WEB_ORIGIN)
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const parsed = params.safeParse(request.params);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid session" });
      if (!enabled || !config.TURN_URLS || !config.TURN_SECRET)
        return reply.code(503).send({ error: "Relay unavailable" });
      const result = await pool.query<Session>(
        `SELECT s.* FROM view_sessions s JOIN machines m
         ON m.id=s.machine_id AND m.account_id=s.account_id
         WHERE s.id=$1 AND s.account_id=$2 AND s.expires_at>now()+interval '1 second'
         AND s.status IN ('requested','connecting','active') AND m.revoked_at IS NULL AND ${liveDuration("s")}`,
        [parsed.data.id, account],
      );
      const session = result.rows[0];
      if (
        !session ||
        !session.expires_at ||
        (session.handoff_browser_token_hash !== null &&
          session.handoff_browser_token_hash !== browserHash(request)) ||
        (session.capability === "desktop:control" && !controlEnabled)
      )
        return reply.code(404).send({ error: "Session unavailable" });
      const { expiresAtMillis, ...server } = relayCredentials(
        config,
        session.id,
        relayExpiry(session.expires_at),
      );
      return { iceServers: [server], expiresAtMillis };
    },
  );

  app.route({
    method: "GET",
    url: "/api/sessions/:id/signal",
    preValidation: async (request, reply) => {
      const parsed = params.safeParse(request.params);
      const query = z
        .object({ role: z.enum(["viewer", "machine"]) })
        .strict()
        .safeParse(request.query);
      if (!enabled || !parsed.success || !query.success)
        return reply.code(403).send({ error: "Session unavailable" });
      if (request.headers.upgrade?.toLowerCase() !== "websocket")
        return reply.code(426).send({ error: "WebSocket required" });
      const result = await pool.query<Session>(
        `SELECT s.* FROM view_sessions s JOIN machines m ON m.id=s.machine_id WHERE s.id=$1 AND ${liveDuration("s")} AND s.status IN ('requested','connecting','active') AND m.revoked_at IS NULL`,
        [parsed.data.id],
      );
      const session = result.rows[0];
      if (
        !session ||
        (session.capability === "desktop:control" && !controlEnabled)
      )
        return reply.code(403).send({ error: "Session unavailable" });
      if (query.data.role === "viewer") {
        if (
          (session.handoff_browser_token_hash !== null &&
            session.handoff_browser_token_hash !== browserHash(request)) ||
          request.headers.origin !== config.WEB_ORIGIN ||
          (await owner(request)) !== session.account_id ||
          (entries.get(session.id)?.viewer &&
            (!entries.get(session.id)?.resumable ||
              entries.get(session.id)?.viewerTokenHash !==
                browserHash(request))) ||
          (entries.get(session.id)?.generation ?? 0) >= MAX_GENERATIONS ||
          (entries.get(session.id)?.viewerTokenHash !== undefined &&
            entries.get(session.id)?.viewerTokenHash !==
              browserHash(request)) ||
          (entries.get(session.id)?.detachedUntil !== undefined &&
            performance.now() >= entries.get(session.id)!.detachedUntil!)
        )
          return reply.code(403).send({ error: "Session unavailable" });
      } else {
        const bearer = request.headers.authorization?.match(
          /^Bearer ([A-Za-z0-9_-]{43})$/,
        )?.[1];
        if (!bearer)
          return reply.code(403).send({ error: "Session unavailable" });
        const known = entries.get(session.id);
        // A host that lost its connection mid-session re-attaches with the same bearer. A dead
        // network sends no close, so the server may still hold the old socket: it is replaced.
        const mayReattach =
          known !== undefined &&
          !known.closed &&
          known.reattaches === true &&
          (known.machineDetachedUntil === undefined
            ? known.machine !== undefined
            : hostReconnectOpen(known.machineDetachedUntil, performance.now()));
        if (mayReattach) {
          const same = await pool.query(
            "SELECT 1 FROM view_sessions WHERE id=$1 AND token_hash=$2 AND status='active'",
            [session.id, digest(bearer)],
          );
          if (!same.rowCount)
            return reply.code(403).send({ error: "Session unavailable" });
          authorized.set(request, { session, role: query.data.role, request });
          return;
        }
        const claimed = await pool.query(
          `UPDATE view_sessions s SET status='connecting' WHERE id=$1 AND token_hash=$2 AND status='requested' AND ${liveDuration("s")} AND EXISTS (SELECT 1 FROM machines m WHERE m.id=s.machine_id AND m.revoked_at IS NULL) RETURNING id`,
          [session.id, digest(bearer)],
        );
        if (!claimed.rowCount)
          return reply.code(403).send({ error: "Session unavailable" });
      }
      authorized.set(request, { session, role: query.data.role, request });
    },
    handler: (_request, reply) =>
      reply.code(426).send({ error: "WebSocket required" }),
    wsHandler: (socket, request) => {
      const auth = authorized.get(request);
      if (!auth) {
        socket.close(1008);
        return;
      }
      const { session, role } = auth;
      // As read when this socket was authorized; a later change is sent to the computer as it happens.
      const { driving } = session;
      let entry = entries.get(session.id);
      if (!entry) {
        const permissions = new SessionPermissionRequests((target, message) =>
          send(entry?.[target], message),
        );
        entry = {
          permissions,
          closed: false,
          serial: Promise.resolve(),
          frames: 0,
          frameWindow: performance.now(),
          pendingFrames: 0,
          generation: 0,
          createdAt: performance.now(),
          reconnectMs: reconnectSeconds(session) * 1000,
        };
        const live = entry;
        let checking = false;
        entry.timer = setInterval(() => {
          if (live.closed) return;
          const watching = live.viewer;
          if (
            watching?.readyState === 1 &&
            performance.now() - (live.viewerPingedAt ?? 0) >= VIEWER_PING_MS
          ) {
            live.viewerPingedAt = performance.now();
            watching.ping(undefined, undefined, () => {});
          }
          if (checking) return;
          live.permissions.expire();
          checking = true;
          void (async () => {
            const valid = await pool.query(
              `SELECT 1 FROM view_sessions s JOIN machines m ON m.id=s.machine_id WHERE s.id=$1 AND ${liveDuration("s")} AND s.status IN ('requested','connecting','active') AND m.revoked_at IS NULL`,
              [session.id],
            );
            const viewer = live.viewer;
            if (viewer && viewer.readyState !== 1 && live.resumable)
              detachViewer(live, viewer);
            if (
              silentHostShouldDetach(
                {
                  machineDetachedUntil: live.machineDetachedUntil,
                  machineRenewedAt: live.machineRenewedAt,
                  reattaches: live.reattaches,
                },
                performance.now(),
              )
            ) {
              // A dead network sends no close. Silence from a host that returns is a detach, not an end:
              // the phone may re-attach within the host window; nothing is captured meanwhile.
              const silent = live.machine;
              detachHost(live);
              silent?.terminate();
            }
            if (
              !valid.rowCount ||
              (live.viewer && live.viewer.readyState !== 1) ||
              (live.machineDetachedUntil === undefined &&
                machineSilent(live.machineRenewedAt, performance.now())) ||
              (live.machineDetachedUntil !== undefined &&
                !hostReconnectOpen(
                  live.machineDetachedUntil,
                  performance.now(),
                )) ||
              (live.detachedUntil !== undefined &&
                performance.now() >= live.detachedUntil)
            ) {
              await finish(session.id);
              return;
            }
            if (live.viewerRequest) {
              const viewerAuth = live.viewerRequest;
              if (
                !viewerAuth ||
                (await owner(viewerAuth)) !== session.account_id
              ) {
                await finish(session.id);
                return;
              }
            }
          })()
            .catch(() => finish(session.id).catch(() => {}))
            .finally(() => {
              checking = false;
            });
        }, 1000);
        entry.timer.unref();
        entries.set(session.id, entry);
      }
      if (role === "viewer" && entry.viewer && entry.resumable) {
        // Same browser, replacing a viewer that died without closing (checked before upgrade).
        const stale = entry.viewer;
        detachViewer(entry, stale);
        stale.terminate();
      }
      if (role === "machine" && entry.machine && entry.reattaches) {
        // Re-attach while the old socket still looks open: drop it and treat it as a detach.
        const old = entry.machine;
        entry.machine = undefined;
        entry.machineDetachedUntil = performance.now() + HOST_RECONNECT_MS;
        old.terminate();
      }
      if (entry[role]) {
        socket.close(1008);
        return;
      }
      entry[role] = socket;
      const resuming = role === "viewer" && entry.detachedUntil !== undefined;
      const hostResuming =
        role === "machine" && entry.machineDetachedUntil !== undefined;
      if (role === "viewer") {
        if (resuming) {
          entry.generation += 1;
          entry.permissions.resume(entry.generation);
        }
        entry.viewerEverAttached = true;
        entry.viewerHeardAt = performance.now();
        entry.viewerRequest = request;
        entry.viewerTokenHash = browserHash(request);
        entry.detachedUntil = undefined;
        (
          socket as WebSocket & { accountRequest?: FastifyRequest }
        ).accountRequest = request;
      }
      if (hostResuming) {
        // New generation: the old peer is dead. The viewer is dropped so its normal reconnect path
        // rebuilds the connection against the returned host; nothing is captured until a fresh lease.
        entry.machineDetachedUntil = undefined;
        entry.machineRenewedAt = undefined;
        if (entry.handOver) {
          entry.handOver = "attached";
          // It has to say something soon, or it counts as gone again.
          entry.machineRenewedAt = performance.now();
        }
        entry.generation += 1;
        entry.permissions.resume(entry.generation);
        const staleViewer = entry.viewer;
        if (staleViewer) {
          detachViewer(entry, staleViewer);
          staleViewer.terminate();
        }
      }
      const live = entry;
      const hostMayReattach = (target: Entry, from: WebSocket) =>
        role === "machine" &&
        target.reattaches === true &&
        !target.closed &&
        target.machine === from &&
        target.machineDetachedUntil === undefined;
      // Short relay credentials are re-issued inside lease replies, so a long session can always
      // rebuild its peer. The lease is already authenticated and checked on every renewal.
      const leaseReply = (nonce: string) => ({
        type: "lease",
        nonce,
        maxAgeMs: 3000,
        permissionsVersion: 1,
        expiresAtMillis: expiryMillis(),
        ...(config.TURN_URLS &&
        (!live.relayRefreshAt || performance.now() >= live.relayRefreshAt)
          ? {
              iceServers:
                ((live.relayRefreshAt = performance.now() + 600_000),
                sessionIce(session)),
            }
          : {}),
      });
      if (role === "viewer")
        socket.on("pong", () => {
          if (live.viewer === socket) live.viewerHeardAt = performance.now();
        });
      // Attach synchronously: upgrade clients may send immediately.
      socket.on("message", (data, binary) => {
        if (role === "viewer" && live.viewer === socket)
          live.viewerHeardAt = performance.now();
        if (live.closed) return;
        if (performance.now() - live.frameWindow >= 60000) {
          live.frames = 0;
          live.frameWindow = performance.now();
        }
        if (
          binary ||
          ++live.frames > 256 ||
          data.toString().length > 65536 ||
          ++live.pendingFrames > 256
        ) {
          void finish(session.id);
          return;
        }
        live.serial = live.serial
          .then(async () => {
            if (live.closed) return;
            if (role === "viewer" && live.viewer !== socket) return;
            const current = await pool.query(
              `SELECT s.status FROM view_sessions s JOIN machines m ON m.id=s.machine_id WHERE s.id=$1 AND ${liveDuration("s")} AND s.status IN ('requested','connecting','active') AND m.revoked_at IS NULL`,
              [session.id],
            );
            if (
              !current.rowCount ||
              (role === "viewer" &&
                (await owner(request)) !== session.account_id)
            ) {
              await finish(session.id);
              return;
            }
            const message = signal.safeParse(JSON.parse(data.toString()));
            if (!message.success) {
              await finish(session.id);
              return;
            }
            const body = message.data;
            // Nothing from the app's next run counts before it has accepted the session.
            if (
              role === "machine" &&
              live.handOver === "attached" &&
              body.type !== "consent"
            ) {
              await finish(session.id);
              return;
            }
            if (
              body.type === "permission-options" ||
              body.type === "permission-hello" ||
              body.type === "permission-request" ||
              body.type === "permission-cancel" ||
              body.type === "permission-decision"
            ) {
              if (
                session.source !== "desktop" ||
                current.rows[0].status !== "active" ||
                body.generation !== live.generation ||
                live.machine?.readyState !== 1 ||
                live.viewer?.readyState !== 1 ||
                !live.viewerRequest ||
                (await owner(live.viewerRequest)) !== session.account_id
              )
                return;
              // A view-only invitation does not imply control. An owner or a
              // helper whose existing grant/relationship permits control can ask.
              const canRequestControl =
                controlEnabled &&
                (session.capability === "desktop:control" ||
                  (
                    await pool.query(
                      `SELECT 1 FROM machines m WHERE m.id=$1 AND m.revoked_at IS NULL
                     AND (m.account_id=$2 OR EXISTS (
                       SELECT 1 FROM support_relationships r WHERE r.id=$3 AND r.machine_id=m.id
                       AND r.helper_account_id=$2 AND r.capability='desktop:control'
                       AND r.revoked_at IS NULL AND r.expires_at>now()
                     ))`,
                      [
                        session.machine_id,
                        session.account_id,
                        session.relationship_id,
                      ],
                    )
                  ).rowCount === 1);
              if (
                live.closed ||
                live[role] !== socket ||
                live.viewer?.readyState !== 1
              )
                return;
              live.permissions.receive(role, body, canRequestControl);
              return;
            }
            if (
              (body.type === "offer" ||
                body.type === "answer" ||
                body.type === "candidate" ||
                body.type === "retry") &&
              (body.generation ?? 0) !== live.generation
            )
              return;
            if (body.type === "renew") {
              if (role === "machine") live.machineRenewedAt = performance.now();
              const viewer = live.viewer as
                (WebSocket & { accountRequest?: FastifyRequest }) | undefined;
              if (role !== "machine" || current.rows[0].status !== "active") {
                await finish(session.id);
                return;
              }
              if (!viewer) {
                // The first viewer may still be attaching; keep leasing for a short, fixed allowance.
                if (
                  !live.viewerEverAttached &&
                  viewerAttachGraceOpen(live.createdAt, performance.now())
                ) {
                  send(socket, leaseReply(body.nonce));
                  return;
                }
                if (
                  !live.resumable ||
                  !live.detachedUntil ||
                  performance.now() >= live.detachedUntil ||
                  !live.viewerRequest ||
                  (await owner(live.viewerRequest)) !== session.account_id
                ) {
                  await finish(session.id);
                  return;
                }
                send(socket, leaseReply(body.nonce));
                return;
              }
              const viewerOwner = viewer.accountRequest
                ? await owner(viewer.accountRequest)
                : null;
              if (
                viewer.readyState !== 1 ||
                !viewer.accountRequest ||
                viewerOwner !== session.account_id
              ) {
                // Diagnostic: which part of the viewer check failed at this renewal.
                app.log.warn(
                  {
                    session: session.id,
                    viewerReadyState: viewer.readyState,
                    hasViewerRequest: Boolean(viewer.accountRequest),
                    ownerMatches: viewerOwner === session.account_id,
                  },
                  "renewal viewer check failed",
                );
                await finish(session.id);
                return;
              }
              send(socket, leaseReply(body.nonce));
              return;
            }
            if (body.type === "stop") {
              await finish(session.id);
              return;
            }
            if (body.type === "consent") {
              if (role !== "machine") {
                await finish(session.id);
                return;
              }
              if (live.handOver === "attached") {
                // The app's next run answers for a session that was already approved by the computer's own policy,
                // which the lookup above checked again. The viewer is on its way back and hears it on arrival.
                live.handOver = undefined;
                live.resumable = body.accepted && body.resumable === true;
                live.reattaches = live.resumable && body.reattaches === true;
                if (!live.resumable)
                  await finish(session.id, body.accepted ? "ended" : "denied");
                return;
              }
              const consent = await pool.query(
                `WITH transitioned AS (
                  UPDATE view_sessions s SET status=$2
                  WHERE id=$1 AND status='connecting' AND ${liveDuration("s")}
                  AND EXISTS (SELECT 1 FROM machines m WHERE m.id=s.machine_id AND m.revoked_at IS NULL)
                  RETURNING account_id,machine_id
                ),
                mine AS (
                  INSERT INTO audit_events(account_id,machine_id,action)
                  SELECT account_id,machine_id,$3 FROM transitioned RETURNING id
                ),
                owners AS (
                  INSERT INTO audit_events(account_id,machine_id,action,actor_account_id)
                  SELECT m.account_id,t.machine_id,$3,t.account_id
                  FROM transitioned t JOIN machines m ON m.id=t.machine_id WHERE m.account_id<>t.account_id
                  RETURNING id
                )
                SELECT id FROM mine`,
                [
                  session.id,
                  body.accepted ? "active" : "denied",
                  body.accepted
                    ? session.capability === "desktop:control" &&
                      body.control !== false
                      ? "desktop.control.accepted"
                      : "desktop.view.accepted"
                    : session.capability === "desktop:control"
                      ? "desktop.control.denied"
                      : "desktop.view.denied",
                ],
              );
              if (!consent.rowCount) {
                await finish(session.id);
                return;
              }
              if (body.accepted) {
                // The owner is told when somebody else connects to their computer.
                const guest = (
                  await pool.query<{
                    owner: string;
                    name: string;
                    email: string;
                  }>(
                    `SELECT m.account_id AS owner,m.name,a.email FROM view_sessions s
                     JOIN machines m ON m.id=s.machine_id JOIN accounts a ON a.id=s.account_id
                     WHERE s.id=$1 AND m.account_id<>s.account_id`,
                    [session.id],
                  )
                ).rows[0];
                if (guest)
                  void tell(guest.owner, "helper-connected", [
                    guest.email,
                    guest.name,
                  ]);
              }
              live.resumable = body.accepted && body.resumable === true;
              live.reattaches = live.resumable && body.reattaches === true;
              live.sameRunOnly = body.sameRunOnly === true;
              live.watching = body.control === false;
              toViewer(live, {
                type: "consent",
                accepted: body.accepted,
                ...(live.resumable ? { resumable: true } : {}),
                ...(body.control === false ? { control: false } : {}),
              });
              if (!body.accepted) await finish(session.id, "denied");
              return;
            }
            if (
              (body.type === "offer" && role !== "machine") ||
              (body.type === "paused" && role !== "machine") ||
              (body.type === "retry" &&
                (role !== "machine" || !live.resumable)) ||
              (body.type === "answer" && role !== "viewer")
            ) {
              await finish(session.id);
              return;
            }
            if (current.rows[0].status !== "active") {
              await finish(session.id);
              return;
            }
            if (role === "viewer") send(live.machine, body);
            else toViewer(live, body);
          })
          .catch(() => finish(session.id).catch(() => {}))
          .finally(() => {
            live.pendingFrames--;
          });
      });
      // The computer answers "declined" and hangs up at once. What it said before hanging up counts first; otherwise
      // the refusal is lost, and both the viewer and the activity only learn that the session ended.
      const hungUp = () => {
        const said = role === "machine" ? live.serial : Promise.resolve();
        void said.then(() => finish(session.id)).catch(() => {});
      };
      socket.on("close", () => {
        if (
          role === "viewer" &&
          live.resumable &&
          !live.closed &&
          live.viewer === socket
        ) {
          // A short transport-recovery window, bounded by original approval.
          detachViewer(live, socket);
        } else if (role === "machine" && live.machine !== socket) {
          // A replaced host socket closing is not the end of the session.
        } else if (hostMayReattach(live, socket)) {
          detachHost(
            live,
            live.sameRunOnly ? HOST_HUNG_UP_MS : HOST_RECONNECT_MS,
          );
        } else if (role !== "viewer" || live.viewer === socket) {
          hungUp();
        }
      });
      socket.on("error", () => {
        // The close event follows; a host that may re-attach is judged there.
        if (hostMayReattach(live, socket)) return;
        if (role === "machine" && live.machine !== socket) return;
        hungUp();
      });
      send(socket, {
        type: "joined",
        role,
        source: session.source,
        capability: session.capability,
        generation: live.generation,
        permissionsVersion: 1,
        driving,
        // A re-attached host gets its own relay user; its old allocation may still be held.
        ...(hostResuming
          ? { iceServers: sessionIce(session, randomBytes(4).toString("hex")) }
          : {}),
      });
      if (role === "viewer" && live.toViewerQueue) {
        const queued = live.toViewerQueue;
        live.toViewerQueue = undefined;
        for (const message of queued) send(socket, message);
      }
      if (resuming) {
        send(socket, {
          type: "consent",
          accepted: true,
          resumable: true,
          ...(live.watching ? { control: false } : {}),
        });
        send(live.machine, {
          type: "viewer-resumed",
          generation: live.generation,
        });
        if (!live.machine) send(socket, { type: "host-away" });
      }
    },
  });
  app.addHook("onClose", async () => {
    const running = [...endings];
    await Promise.allSettled([
      ...running,
      ...[...entries.keys()].map((id) => finish(id)),
    ]);
  });
  async function pending(
    machineId: string,
    options?: { wait: boolean; handled?: string; signal: AbortSignal },
  ) {
    if (!enabled) return [];
    async function load() {
      const offered = [...entries]
        .filter(([, entry]) => !entry.closed && entry.handOver === "offered")
        .map(([id]) => id);
      const result = await pool.query<Session & { controller: string }>(
        `SELECT s.*,CASE WHEN a.guest_expires_at IS NOT NULL THEN 'Guest helper (no account)' ELSE a.email END AS controller FROM view_sessions s JOIN accounts a ON a.id=s.account_id JOIN machines m ON m.id=s.machine_id WHERE s.machine_id=$1 AND m.revoked_at IS NULL AND ((s.status='requested' AND s.created_at>now()-interval '119 seconds') OR (s.status='active' AND s.approval='policy' AND s.id=ANY($2::uuid[]))) AND ${liveDuration("s", 1)} ORDER BY s.created_at LIMIT 1`,
        [machineId, offered],
      );
      return result.rows
        .filter((session) => session.id !== options?.handled)
        .map((session) => ({
          id: session.id,
          token: token(session),
          controller: session.controller,
          source: session.source,
          capability: session.capability,
          expiresAtMillis: expiryMillis(),
          approval: session.approval,
          displayId: session.display_id,
          viaRelationship: session.relationship_id !== null,
          ...(session.viewer_key ? { viewerKey: session.viewer_key } : {}),
          ...(session.tools ? { tools: session.tools } : {}),
          approvalExpiresAtMillis: session.created_at.getTime() + 120000,
          reconnectSeconds: reconnectSeconds(session),
          iceServers: sessionIce(session),
          iceTransportPolicy,
        }));
    }
    // Register before reading so a commit between the read and wait is not lost.
    const waiting =
      options?.wait && !closing
        ? waitForRequest(machineId, options.signal)
        : undefined;
    try {
      const grants = await load();
      if (grants.length || !waiting || options?.signal.aborted) return grants;
      await waiting.promise;
      if (options?.signal.aborted) return [];
      // Always re-read authorization/state; notification itself grants nothing.
      return await load();
    } finally {
      waiting?.finish();
    }
  }
  // The computer's app reports in as a new run, so the run that served its sessions is gone and cannot return to them.
  // Those the computer's own policy approved are offered to the new run, and the viewer's normal reconnect brings the
  // picture back. A person's Allow belonged to the run that asked for it, and ends with it.
  async function hostRestarted(machineId: string) {
    const live = await pool.query<{ id: string; approval: string }>(
      "SELECT id,approval FROM view_sessions WHERE machine_id=$1 AND status IN ('connecting','active')",
      [machineId],
    );
    for (const row of live.rows) {
      const entry = entries.get(row.id);
      // Only apps that return to a session know how to take one over.
      if (!entry || entry.closed || !entry.reattaches) continue;
      const lately = (entry.handedOver ?? []).filter(
        (at) => performance.now() - at < HAND_OVER_SPAN_MS,
      );
      if (
        row.approval !== "policy" ||
        entry.sameRunOnly ||
        lately.length >= MAX_HAND_OVERS
      ) {
        await finish(row.id);
        continue;
      }
      entry.handedOver = [...lately, performance.now()];
      const gone = entry.machine;
      detachHost(entry);
      gone?.terminate();
      entry.handOver = "offered";
    }
  }
  // Ends sessions that relied on shares that were just revoked.
  async function endRelationshipSessions(relationships: string[]) {
    if (!relationships.length) return;
    const live = await pool.query<{ id: string }>(
      "SELECT id FROM view_sessions WHERE relationship_id=ANY($1::uuid[]) AND status IN ('requested','connecting','active')",
      [relationships],
    );
    for (const row of live.rows) await finish(row.id);
  }
  // Ends every live session on one computer, for a computer that was just revoked or finished.
  async function endMachineSessions(machineId: string) {
    await pool.query(
      "UPDATE signin_leases SET ended_at=COALESCE(ended_at,now()),ended_reason='invalidated',handoff_expires_at=NULL WHERE machine_id=$1 AND (ended_at IS NULL OR handoff_expires_at IS NOT NULL)",
      [machineId],
    );
    const live = await pool.query<{ id: string }>(
      "SELECT id FROM view_sessions WHERE machine_id=$1 AND status IN ('requested','connecting','active')",
      [machineId],
    );
    for (const row of live.rows) await finish(row.id);
  }
  // Whether this connection's input counts (ADR 0076). The computer drops input from anyone who is not driving.
  function tellDriver(id: string, driving: boolean) {
    const machine = entries.get(id)?.machine;
    if (machine?.readyState !== 1) return false;
    send(machine, { type: "driver", driving });
    return true;
  }
  return {
    pending,
    wake,
    tellDriver,
    controlEnabled,
    enabled,
    endRelationshipSessions,
    endMachineSessions,
    hostRestarted,
    stopSession: finish,
  };
}
