// The list behind the bell (ADR 0090), and telling an owner, if they asked, that a computer went offline or came back.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import { NOTICES, type NoticeKind } from "./account-mail.js";
import type { Tell } from "./account-notices.js";
import { promptsOf } from "./prompts.js";

/** Reachable in any way: the app, the status service before sign-in, or the sign-in service. */
const heardWithin = (interval: string) => `(
  COALESCE(m.last_seen_at>now()-interval '${interval}',false)
  OR EXISTS (SELECT 1 FROM boot_agents b WHERE b.machine_id=m.id AND b.last_seen_at>now()-interval '${interval}')
  OR EXISTS (SELECT 1 FROM signin_endpoints s WHERE s.machine_id=m.id AND s.last_seen_at>now()-interval '${interval}'))`;
/** Long enough that a restart or a short network drop is not news. */
const GONE_AFTER = "5 minutes";
const seenBefore =
  "(m.last_seen_at IS NOT NULL OR EXISTS (SELECT 1 FROM boot_agents b WHERE b.machine_id=m.id AND b.last_seen_at IS NOT NULL))";

/** Computers that are off right now are not news. */
export const nothingNew = (pool: Pool, account: string) =>
  pool.query(
    `UPDATE machines m SET reported_offline=NOT ${heardWithin(GONE_AFTER)} WHERE m.account_id=$1`,
    [account],
  );

export async function reportAvailability(pool: Pool, tell: Tell) {
  for (const [offline, kind, when] of [
    [true, "computer-offline", `NOT ${heardWithin(GONE_AFTER)}`],
    [false, "computer-online", heardWithin("45 seconds")],
  ] as const) {
    const changed = await pool.query<{ account_id: string; name: string }>(
      `UPDATE machines m SET reported_offline=$1 FROM accounts a
       WHERE a.id=m.account_id AND (a.notify_status OR EXISTS (SELECT 1 FROM phone_alerts p JOIN machines o ON o.id=p.machine_id
           WHERE p.devices AND o.account_id=a.id AND o.revoked_at IS NULL)) AND m.revoked_at IS NULL AND m.reported_offline<>$1
         AND ${seenBefore} AND ${when}
       RETURNING m.account_id,m.name`,
      [offline],
    );
    for (const machine of changed.rows)
      await tell(machine.account_id, kind, [machine.name]);
  }
}

export function registerNotifications(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
) {
  app.get("/api/notifications", async (request, reply) => {
    reply.header("Cache-Control", "no-store");
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const rows = await pool.query<{ kind: NoticeKind; unread: boolean }>(
      `SELECT n.id,n.kind,n.detail,n.created_at AS "at",n.created_at>a.notices_seen_at AS unread
       FROM account_notices n JOIN accounts a ON a.id=n.account_id
       WHERE n.account_id=$1 ORDER BY n.created_at DESC,n.id LIMIT 50`,
      [account],
    );
    return {
      prompts: await promptsOf(pool, account),
      notifications: rows.rows.map((row) => ({
        ...row,
        title: NOTICES[row.kind].title,
      })),
    };
  });
  app.post("/api/notifications/seen", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    // The newest one shown, so one that arrived meanwhile stays unread.
    const body = z.strictObject({ newest: z.uuid() }).safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid request" });
    await pool.query(
      `UPDATE accounts a SET notices_seen_at=GREATEST(a.notices_seen_at,n.created_at)
       FROM account_notices n WHERE a.id=$1 AND n.id=$2 AND n.account_id=a.id`,
      [account, body.data.newest],
    );
    return { ok: true };
  });
  app.get("/api/notifications/settings", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const row = await pool.query<{ status: boolean }>(
      "SELECT notify_status AS status FROM accounts WHERE id=$1",
      [account],
    );
    return row.rows[0]!;
  });
  app.post("/api/notifications/settings", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const body = z
      .strictObject({ status: z.boolean() })
      .safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid request" });
    if (body.data.status) await nothingNew(pool, account);
    await pool.query("UPDATE accounts SET notify_status=$2 WHERE id=$1", [
      account,
      body.data.status,
    ]);
    return { ok: true };
  });
}
