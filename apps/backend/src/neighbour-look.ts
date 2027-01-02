// A neighbour that looks (ADR 0128): the owner asks another of their computers on the same network whether a gone one
// still answers there. The server passes the gone computer's hardware addresses, which it already has for waking it
// (ADR 0042), and keeps the one-word answer for a day. No address of that network ever comes here.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import {
  type Look,
  lookAnswered,
  lookAnsweredMessage,
} from "../../../packages/protocol/src/index.js";

const machineParams = z.object({ id: z.uuid() });
const ownerLimit = {
  config: { rateLimit: { max: 10, timeWindow: "1 minute" } },
} as const;
const agentLimit = {
  config: { rateLimit: { max: 30, timeWindow: "1 minute" } },
} as const;

/** Another of the owner's computers on the same network, seen just now, whose user lets it look. */
export const neighbourThatLooksSql = (target: string) => `
  SELECT v.id,v.name FROM machines v, machines t
  WHERE t.id=${target} AND v.account_id=t.account_id AND v.id<>t.id AND v.revoked_at IS NULL AND v.support_link_id IS NULL
    AND v.looks_ready AND v.lan_key=t.lan_key AND v.public_ip_hash=t.public_ip_hash
    AND v.last_seen_at>now()-interval '45 seconds'
  ORDER BY v.last_seen_at DESC LIMIT 1`;

export function registerNeighbourLook(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
  ) => Promise<boolean>,
  wake: (machineId: string) => void,
) {
  app.post("/api/machines/:id/look", ownerLimit, async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = machineParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid machine" });
    const client = await pool.connect();
    try {
      await client.query("BEGIN");
      const target = await client.query<{
        macs: string[] | null;
        online: boolean;
        phone: boolean;
      }>(
        `SELECT macs,phone,COALESCE(last_seen_at>now()-interval '45 seconds',false) AS online
         FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND support_link_id IS NULL FOR UPDATE`,
        [path.data.id, account],
      );
      const row = target.rows[0];
      if (!row) {
        await client.query("ROLLBACK");
        return reply.code(404).send({ error: "Computer unavailable" });
      }
      if (row.online) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "It is online" });
      }
      // Phones leave networks all day; a missing one says nothing.
      if (row.phone || !row.macs?.length) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Nothing can look for it" });
      }
      const recent = await client.query(
        "SELECT 1 FROM machine_looks WHERE target_machine_id=$1 AND created_at>now()-interval '20 seconds'",
        [path.data.id],
      );
      if (recent.rowCount) {
        await client.query("ROLLBACK");
        return reply.code(429).send({ error: "Already asked" });
      }
      const via = (
        await client.query<{ id: string; name: string }>(
          neighbourThatLooksSql("$1"),
          [path.data.id],
        )
      ).rows[0];
      if (!via) {
        await client.query("ROLLBACK");
        return reply
          .code(409)
          .send({ error: "No computer on its network may look" });
      }
      await client.query(
        "INSERT INTO machine_looks(id,target_machine_id,via_machine_id,macs) VALUES (gen_random_uuid(),$1,$2,$3)",
        [path.data.id, via.id, row.macs],
      );
      await client.query(
        "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,'machine.look.requested')",
        [account, path.data.id],
      );
      await client.query("COMMIT");
      wake(via.id);
      return { ok: true, via: via.name };
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
  });

  // The latest question about this computer within ten minutes, with its answer once there is one.
  app.get("/api/machines/:id/look", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = machineParams.safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid machine" });
    const found = await pool.query<Look>(
      `SELECT v.name AS via,l.answer,l.created_at AS at,
         (l.answer IS NULL AND l.created_at<now()-interval '2 minutes') AS late
       FROM machine_looks l JOIN machines t ON t.id=l.target_machine_id JOIN machines v ON v.id=l.via_machine_id
       WHERE l.target_machine_id=$1 AND t.account_id=$2 AND l.created_at>now()-interval '10 minutes'
       ORDER BY l.created_at DESC LIMIT 1`,
      [path.data.id, account],
    );
    return { look: found.rows[0] ?? null };
  });

  app.post("/api/agent/look", agentLimit, async (request, reply) => {
    const parsed = lookAnswered.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const body = parsed.data;
    if (
      Math.abs(Date.now() - body.timestamp) > 30_000 ||
      !(await signedByMachine(
        body.machineId,
        lookAnsweredMessage(body),
        body.signature,
      ))
    )
      return reply.code(401).send({ error: "Request rejected" });
    const first = await pool.query(
      "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
      [body.machineId, body.nonce],
    );
    if (!first.rowCount)
      return reply.code(409).send({ error: "Request rejected" });
    // Only the computer that was asked, once, and while the question is fresh.
    const kept = await pool.query(
      `UPDATE machine_looks SET answer=$3,answered_at=now()
       WHERE id=$1 AND via_machine_id=$2 AND delivered_at IS NOT NULL AND answer IS NULL
         AND created_at>now()-interval '2 minutes'
       RETURNING id`,
      [body.look, body.machineId, body.answer],
    );
    if (!kept.rowCount) return reply.code(404).send({ error: "Not asked" });
    return { ok: true };
  });
}

/** Questions for this computer, each delivered once, and only while its user still lets it look. */
export async function looksFor(
  pool: Pool,
  machineId: string,
  allowed: boolean,
) {
  if (!allowed) return [];
  const asked = await pool.query<{ id: string; macs: string[] }>(
    `UPDATE machine_looks SET delivered_at=now()
     WHERE via_machine_id=$1 AND delivered_at IS NULL AND created_at>now()-interval '2 minutes'
     RETURNING id,macs`,
    [machineId],
  );
  return asked.rows;
}
