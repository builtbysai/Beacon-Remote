// A terminal that finishes its work after a disconnect (ADR 0080, item 9), and staying reachable while plugged in
// (ADR 0127). The owner allows each on the computer's page. While a terminal runs alone, the computer asks here every few
// seconds whether it may go on, and says how it ended; nothing typed or shown ever comes here.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import {
  TERMINAL_FINISH_MAX_MINUTES,
  terminalEnded,
  terminalEndedMessage,
  terminalLinger,
  terminalLingerMessage,
  type TerminalEnd,
} from "../../../packages/protocol/src/index.js";
import type { Tell } from "./account-notices.js";

const machineParams = z.object({ id: z.uuid() });
const onOff = z.object({ on: z.boolean() }).strict();
/** A minute of slack for the computer's clock. */
const LONGEST_MS = (TERMINAL_FINISH_MAX_MINUTES + 1) * 60_000;
const agentLimit = {
  config: { rateLimit: { max: 30, timeWindow: "1 minute" } },
} as const;

const ENDED: Record<Exclude<TerminalEnd, "finished">, string> = {
  limit: "Its time limit was reached",
  stopped: "It was stopped",
  offline: "The computer went offline",
  refused: "It was no longer allowed to go on",
  failed: "It could not go on",
};

export function registerTerminalFinish(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
  ) => Promise<boolean>,
  tell: Tell,
) {
  /** The owner's own computer, still there. */
  async function ownersMachine(request: FastifyRequest) {
    const account = await owner(request);
    if (!account) return { ok: false as const, error: 401 as const };
    const path = machineParams.safeParse(request.params);
    if (!path.success) return { ok: false as const, error: 400 as const };
    const found = await pool.query<{
      terminal_finish_ready: boolean;
      stay_reachable_ready: boolean;
    }>(
      "SELECT terminal_finish_ready,stay_reachable_ready FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND support_link_id IS NULL",
      [path.data.id, account],
    );
    const row = found.rows[0];
    if (!row) return { ok: false as const, error: 404 as const };
    return { ok: true as const, account, machine: path.data.id, ...row };
  }
  const refuse = (error: 400 | 401 | 404) =>
    ({
      400: { error: "Invalid request" },
      401: { error: "Sign in required" },
      404: { error: "Computer unavailable" },
    })[error];

  app.post("/api/machines/:id/terminal-finish", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const found = await ownersMachine(request);
    if (!found.ok) return reply.code(found.error).send(refuse(found.error));
    const body = onOff.safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid request" });
    // Never promise what the computer cannot do. Turning it off is always possible.
    if (body.data.on && !found.terminal_finish_ready)
      return reply
        .code(412)
        .send({ error: "Update Beacon Remote on this computer first" });
    // Turning it off also stops a terminal that runs alone now.
    const changed = await pool.query(
      `WITH changed AS (
         UPDATE machines SET terminal_finish=$3,terminal_stop_at=CASE WHEN $3 THEN terminal_stop_at ELSE now() END
         WHERE id=$1 AND account_id=$2 AND terminal_finish IS DISTINCT FROM $3 RETURNING id)
       INSERT INTO audit_events(account_id,machine_id,action)
       SELECT $2,id,'machine.terminal-finish.'||CASE WHEN $3 THEN 'on' ELSE 'off' END FROM changed RETURNING machine_id`,
      [found.machine, found.account, body.data.on],
    );
    return { ok: true, changed: (changed.rowCount ?? 0) > 0 };
  });

  app.post("/api/machines/:id/stay-reachable", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const found = await ownersMachine(request);
    if (!found.ok) return reply.code(found.error).send(refuse(found.error));
    const body = onOff.safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid request" });
    if (body.data.on && !found.stay_reachable_ready)
      return reply
        .code(412)
        .send({ error: "Update Beacon Remote on this computer first" });
    const changed = await pool.query(
      `WITH changed AS (
         UPDATE machines SET stay_reachable=$3
         WHERE id=$1 AND account_id=$2 AND stay_reachable IS DISTINCT FROM $3 RETURNING id)
       INSERT INTO audit_events(account_id,machine_id,action)
       SELECT $2,id,'machine.stay-reachable.'||CASE WHEN $3 THEN 'on' ELSE 'off' END FROM changed RETURNING machine_id`,
      [found.machine, found.account, body.data.on],
    );
    return { ok: true, changed: (changed.rowCount ?? 0) > 0 };
  });

  // The owner's Stop from the web: every terminal that runs alone there now ends at its next question.
  app.post("/api/machines/:id/terminal/stop", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const found = await ownersMachine(request);
    if (!found.ok) return reply.code(found.error).send(refuse(found.error));
    await pool.query(
      `WITH stopped AS (UPDATE machines SET terminal_stop_at=now() WHERE id=$1 RETURNING id)
       INSERT INTO audit_events(account_id,machine_id,action) SELECT $2,id,'machine.terminal.stopped' FROM stopped`,
      [found.machine, found.account],
    );
    return { ok: true };
  });

  /** A fresh, signed message from the computer, said once. */
  async function fromMachine(
    machineId: string,
    timestamp: number,
    nonce: string,
    message: string,
    signature: string,
  ) {
    if (
      Math.abs(Date.now() - timestamp) > 30_000 ||
      !(await signedByMachine(machineId, message, signature))
    )
      return 401 as const;
    const first = await pool.query(
      "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
      [machineId, nonce],
    );
    return first.rowCount ? null : (409 as const);
  }

  app.post("/api/agent/terminal/linger", agentLimit, async (request, reply) => {
    const parsed = terminalLinger.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const body = parsed.data;
    const refused = await fromMachine(
      body.machineId,
      body.timestamp,
      body.nonce,
      terminalLingerMessage(body),
      body.signature,
    );
    if (refused) return reply.code(refused).send({ error: "Request rejected" });
    // It may go on while everything that let it start still stands: the permission, the owner's own connection from a
    // browser that is still signed in and not removed (either deletes the connection's record), the computer's access
    // as it was then, and no Stop since the connection began.
    const allowed = await pool.query(
      `UPDATE machines m SET terminal_linger_lease=$2,terminal_linger_seen_at=now(),
         terminal_linger_until=LEAST(to_timestamp($3::double precision/1000),now()+make_interval(secs=>$4::double precision/1000))
       FROM signin_leases s, browser_sessions b, machine_access p
       WHERE m.id=$1 AND m.revoked_at IS NULL AND m.support_link_id IS NULL AND m.terminal_finish
         AND s.id=$2 AND s.machine_id=m.id AND s.account_id=m.account_id
         AND s.ended_reason IS DISTINCT FROM 'invalidated'
         AND b.token_hash=s.browser_token_hash AND b.account_id=m.account_id
         AND p.machine_id=m.id AND p.version=s.policy_version AND p.mode='trusted' AND p.allow_control
         AND (m.terminal_stop_at IS NULL OR m.terminal_stop_at<s.created_at)
       RETURNING m.id`,
      [body.machineId, body.lease, body.untilMillis, LONGEST_MS],
    );
    return { goOn: (allowed.rowCount ?? 0) > 0 };
  });

  app.post("/api/agent/terminal/ended", agentLimit, async (request, reply) => {
    const parsed = terminalEnded.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const body = parsed.data;
    const refused = await fromMachine(
      body.machineId,
      body.timestamp,
      body.nonce,
      terminalEndedMessage(body),
      body.signature,
    );
    if (refused) return reply.code(refused).send({ error: "Request rejected" });
    // The connection's record may already be gone (the browser signed out), so the computer names its owner.
    const machine =
      (
        await pool.query<{ account_id: string; name: string }>(
          `UPDATE machines SET terminal_linger_lease=NULL,terminal_linger_until=NULL,terminal_linger_seen_at=NULL
         WHERE id=$1 AND terminal_linger_lease IS NOT DISTINCT FROM $2 RETURNING account_id,name`,
          [body.machineId, body.lease],
        )
      ).rows[0] ??
      (
        await pool.query<{ account_id: string; name: string }>(
          "SELECT account_id,name FROM machines WHERE id=$1",
          [body.machineId],
        )
      ).rows[0]!;
    await tell(
      machine.account_id,
      body.how === "finished" ? "terminal-finished" : "terminal-stopped",
      [
        machine.name,
        body.how === "finished"
          ? `Exit code ${body.code ?? 0}`
          : ENDED[body.how],
      ],
    );
    return { ok: true };
  });
}
