// Why a computer is gone (ADR 0117): the changes between there, asleep, off and silent, from the reports it sends anyway,
// and whether the other computers of its network fell silent with it.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import { goneSql } from "./machine-readiness.js";

/** Writes down what changed, for one computer or for all. Phones doze all day and are left out. */
export async function noteChanges(pool: Pool, machine: string | null) {
  await pool.query(
    `WITH heard AS (
       SELECT m.id,GREATEST(m.last_seen_at,b.last_seen_at) AS last,
         CASE WHEN ${goneSql} THEN b.state
           WHEN m.last_seen_at>now()-interval '45 seconds' THEN 'online'
           WHEN b.last_seen_at>now()-interval '45 seconds' THEN CASE
             WHEN b.state IN ('locked','signed-out') THEN 'windows'
             WHEN b.state='starting' AND b.state_since<now()-interval '3 minutes'
               AND COALESCE(m.last_seen_at<now()-interval '3 minutes',true) THEN 'app' END
           WHEN GREATEST(m.last_seen_at,b.last_seen_at)<now()-interval '2 minutes' THEN 'silent' END AS state
       FROM machines m LEFT JOIN boot_agents b ON b.machine_id=m.id
       WHERE m.revoked_at IS NULL AND NOT m.phone AND m.support_link_id IS NULL AND ($1::uuid IS NULL OR m.id=$1)
     )
     INSERT INTO machine_timeline(machine_id,state,at)
     SELECT id,state,CASE WHEN state IN ('asleep','off','silent') THEN last ELSE now() END FROM heard
     WHERE state IS NOT NULL AND state IS DISTINCT FROM
       (SELECT t.state FROM machine_timeline t WHERE t.machine_id=heard.id ORDER BY t.id DESC LIMIT 1)`,
    [machine],
  );
}

export function registerTimeline(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
) {
  app.get("/api/machines/:id/timeline", async (request, reply) => {
    reply.header("Cache-Control", "no-store");
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid computer" });
    const found = await pool.query<{
      lastHeardAt: Date | null;
      signsOff: boolean;
      others: "there" | "silent" | null;
    }>(
      `SELECT h.last AS "lastHeardAt",(b.last_seen_at IS NOT NULL) AS "signsOff",
         CASE WHEN h.last>now()-interval '45 seconds' OR ${goneSql} THEN NULL
           WHEN bool_or(o.last>now()-interval '45 seconds') THEN 'there'
           WHEN bool_or(NOT o.gone AND abs(extract(epoch FROM o.last-h.last))<=120) THEN 'silent' END AS others
       FROM machines m LEFT JOIN boot_agents b ON b.machine_id=m.id
       CROSS JOIN LATERAL (SELECT GREATEST(m.last_seen_at,b.last_seen_at) AS last) h
       LEFT JOIN LATERAL (
         SELECT GREATEST(n.last_seen_at,nb.last_seen_at) AS last,COALESCE(nb.state IN ('asleep','off'),false) AS gone
         FROM machines n LEFT JOIN boot_agents nb ON nb.machine_id=n.id
         WHERE n.account_id=m.account_id AND n.id<>m.id AND n.revoked_at IS NULL AND NOT n.phone
           AND n.support_link_id IS NULL AND n.lan_key=m.lan_key AND n.public_ip_hash=m.public_ip_hash) o ON true
       WHERE m.id=$1 AND m.account_id=$2 AND m.revoked_at IS NULL
       GROUP BY m.id,h.last,b.last_seen_at,b.state`,
      [path.data.id, account],
    );
    if (!found.rowCount)
      return reply.code(404).send({ error: "Computer not found" });
    const changes = await pool.query<{ state: string; at: Date }>(
      "SELECT state,at FROM machine_timeline WHERE machine_id=$1 ORDER BY id DESC LIMIT 40",
      [path.data.id],
    );
    return { ...found.rows[0]!, changes: changes.rows };
  });
}
