// Alerts on a phone (ADR 0094): the list behind the bell, on the phones its owner chose. The push itself says nothing;
// the phone fetches what waits with its own signature.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import { NOTICES, type NoticeKind } from "./account-mail.js";
import { askedFrom } from "./asked-from.js";
import { nothingNew } from "./notifications.js";
import { type OpenPrompt, openPrompts, promptFields } from "./prompts.js";
import type { Push } from "./push.js";

type Category = "security" | "devices" | "people";
/** Whatever is not named here is about the safety of the account. */
const CATEGORIES: Partial<Record<NoticeKind, Category>> = {
  "computer-added": "devices",
  "computer-removed": "devices",
  "computer-offline": "devices",
  "computer-online": "devices",
  "drive-low": "devices",
  "copy-finished": "devices",
  "copy-stopped": "devices",
  "terminal-finished": "devices",
  "terminal-stopped": "devices",
  "helper-connected": "people",
  "helper-removed": "people",
};
const kinds = (category: Category) =>
  Object.keys(NOTICES).filter(
    (kind) => (CATEGORIES[kind as NoticeKind] ?? "security") === category,
  );
const KINDS = [kinds("security"), kinds("devices"), kinds("people")];

const hour = "extract(hour FROM now() AT TIME ZONE p.time_zone)";
const quiet = `(p.quiet_from IS NOT NULL AND CASE WHEN p.quiet_from<=p.quiet_to
  THEN ${hour}>=p.quiet_from AND ${hour}<p.quiet_to ELSE ${hour}>=p.quiet_from OR ${hour}<p.quiet_to END)`;
/** What waits for phones; $1 to $3 are the kinds of each category. A phone is not told about itself. */
const waiting = `phone_alerts p JOIN machines m ON m.id=p.machine_id AND m.revoked_at IS NULL AND m.support_link_id IS NULL
  JOIN account_notices n ON n.account_id=m.account_id AND n.created_at>p.since AND n.created_at>now()-interval '1 day' AND n.id<>ALL(p.shown)
    AND (p.security AND n.kind=ANY($1::text[])
      OR NOT ${quiet} AND (p.devices AND n.kind=ANY($2::text[]) AND n.detail[1] IS DISTINCT FROM m.name
        OR p.people AND n.kind=ANY($3::text[])))`;

/**
 * The prompts this phone should show now (ADR 0103). None on a computer its owner is connected to: they see it
 * there. The phone shows exactly these, so one that is answered or gone disappears from it.
 */
const promptsFor = `ARRAY(SELECT q.id FROM ${openPrompts} WHERE c.account_id=m.account_id AND p.prompts AND NOT ${quiet}
  AND NOT EXISTS (SELECT 1 FROM signin_leases l WHERE l.machine_id=c.id AND l.ended_at IS NULL AND l.expires_at>now())
  ORDER BY q.id)`;

/** Whether this phone should ask for its alerts now. */
export async function alertsWait(pool: Pool, machineId: string) {
  const found = await pool.query(
    `SELECT 1 FROM ${waiting} WHERE p.machine_id=$4
     UNION ALL SELECT 1 FROM phone_alerts p JOIN machines m ON m.id=p.machine_id AND m.revoked_at IS NULL AND m.support_link_id IS NULL
       WHERE p.machine_id=$4 AND p.prompts_shown<>${promptsFor} LIMIT 1`,
    [...KINDS, machineId],
  );
  return Boolean(found.rowCount);
}

/**
 * Knocks at the phones whose prompts changed: one account's when a computer said so, everyone's now and then for those
 * a computer fell silent about. A connected phone too, since a prompt waits two minutes only.
 */
export async function promptPhones(pool: Pool, push: Push, account?: string) {
  const phones = await pool.query<{ id: string; fresh: boolean }>(
    `UPDATE phone_alerts k SET prompts_knocked=due.now FROM (
       SELECT p.machine_id AS id,o.now,NOT o.now<@(p.prompts_knocked||p.prompts_shown) AS fresh
       FROM phone_alerts p JOIN machines m ON m.id=p.machine_id AND m.revoked_at IS NULL AND m.support_link_id IS NULL
         CROSS JOIN LATERAL (SELECT ${promptsFor} AS now) o
       WHERE ($1::uuid IS NULL OR m.account_id=$1) AND o.now<>p.prompts_shown AND o.now<>p.prompts_knocked
         AND EXISTS (SELECT 1 FROM push_registrations r WHERE r.machine_id=m.id)) due
     WHERE k.machine_id=due.id RETURNING k.machine_id AS id,due.fresh`,
    [account ?? null],
  );
  // One that is gone may wait until the phone wakes: it takes the alert down by itself after two minutes.
  await Promise.all(phones.rows.map(({ id, fresh }) => push.alert(id, fresh)));
}

/**
 * Knocks at the phones that have something new to show: one account's when something happened, everyone's once a minute
 * for those whose quiet hours ended, that fell silent just after, or that Google could not be told about. A connected
 * phone hears it with its presence.
 */
export async function alertPhones(pool: Pool, push: Push, account?: string) {
  const phones = await pool.query<{ id: string; urgent: boolean }>(
    `UPDATE phone_alerts k SET knocked=due.ids FROM (
       SELECT m.id,array_agg(n.id) AS ids,bool_or(n.kind=ANY($1::text[]) AND n.id<>ALL(p.knocked)) AS urgent FROM ${waiting}
       WHERE ($4::uuid IS NULL OR m.account_id=$4) AND NOT COALESCE(m.last_seen_at>now()-interval '45 seconds',false)
         AND EXISTS (SELECT 1 FROM push_registrations r WHERE r.machine_id=m.id)
       GROUP BY m.id HAVING bool_or(n.id<>ALL(p.knocked))) due
     WHERE k.machine_id=due.id RETURNING k.machine_id AS id,due.urgent`,
    [...KINDS, account ?? null],
  );
  await Promise.all(
    phones.rows.map(async ({ id, urgent }) => {
      if (!(await push.alert(id, urgent)))
        await pool.query(
          "UPDATE phone_alerts SET knocked='{}' WHERE machine_id=$1",
          [id],
        );
    }),
  );
}

const asked = z.strictObject({
  version: z.literal(1),
  machineId: z.uuid(),
  timestamp: z.number().int(),
  nonce: z.uuid(),
  /** The alerts this phone has just shown. Only these are done: others may be waiting for the end of quiet hours. */
  shown: z.array(z.uuid()).max(10),
  signature: z.string().max(128),
});
export const alertsMessage = (
  machineId: string,
  timestamp: number,
  nonce: string,
  shown: string[],
) =>
  `beacon-remote:alerts:v1\n${machineId}\n${timestamp}\n${nonce}\n${shown.join(",")}`;

const clock = z.number().int().min(0).max(23);
const choice = z.strictObject({
  security: z.boolean(),
  devices: z.boolean(),
  people: z.boolean(),
  prompts: z.boolean(),
  quiet: z
    .strictObject({ from: clock, to: clock })
    .refine(({ from, to }) => from !== to)
    .nullable(),
});

export function registerPhoneAlerts(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  signedByMachine: (
    machineId: string,
    message: string,
    signature: string,
  ) => Promise<boolean>,
) {
  app.post(
    "/api/agent/alerts",
    { config: { rateLimit: { max: 30, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = asked.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid request" });
      const { machineId, timestamp, nonce, shown, signature } = parsed.data;
      if (
        Math.abs(Date.now() - timestamp) > 30_000 ||
        !(await signedByMachine(
          machineId,
          alertsMessage(machineId, timestamp, nonce, shown),
          signature,
        ))
      )
        return reply.code(401).send({ error: "Request rejected" });
      const first = await pool.query(
        "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
        [machineId, nonce],
      );
      if (!first.rowCount)
        return reply.code(409).send({ error: "Request rejected" });
      if (shown.length)
        await pool.query(
          `UPDATE phone_alerts p SET shown=ARRAY(
             SELECT n.id FROM account_notices n JOIN machines m ON m.account_id=n.account_id
             WHERE m.id=p.machine_id AND n.created_at>now()-interval '1 day' AND n.id=ANY(p.shown||$2::uuid[]))
           WHERE p.machine_id=$1`,
          [machineId, shown],
        );
      const rows = await pool.query<{
        id: string;
        kind: NoticeKind;
        detail: string[];
        at: Date;
      }>(
        `SELECT n.id,n.kind,n.detail,n.created_at AS "at" FROM ${waiting}
         WHERE p.machine_id=$4 ORDER BY n.created_at,n.id LIMIT 10`,
        [...KINDS, machineId],
      );
      const prompts = (
        await pool.query<{ shown: string[] }>(
          `UPDATE phone_alerts k SET prompts_shown=due.now,prompts_knocked=due.now FROM (
             SELECT p.machine_id,${promptsFor} AS now FROM phone_alerts p JOIN machines m ON m.id=p.machine_id AND m.revoked_at IS NULL AND m.support_link_id IS NULL
             WHERE p.machine_id=$1) due
           WHERE k.machine_id=due.machine_id RETURNING due.now AS shown`,
          [machineId],
        )
      ).rows[0]?.shown;
      const open = await pool.query<OpenPrompt>(
        `SELECT ${promptFields} FROM ${openPrompts}
         WHERE q.id=ANY($1::uuid[]) ORDER BY q.opened_at`,
        [prompts ?? []],
      );
      reply.header("Cache-Control", "no-store");
      return {
        // All of them, every time: the phone takes down what is not named here.
        prompts: open.rows,
        alerts: rows.rows.map(({ id, kind, detail, at }) => ({
          id,
          category: CATEGORIES[kind] ?? "security",
          title: NOTICES[kind].title.replace(/\.$/, ""),
          text: detail.join(" · "),
          at,
        })),
      };
    },
  );

  app.get("/api/machines/:id/alerts", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    if (!path.success)
      return reply.code(400).send({ error: "Invalid request" });
    const row = (
      await pool.query(
        `SELECT COALESCE(p.security,false) AS security,COALESCE(p.devices,false) AS devices,COALESCE(p.people,false) AS people,
           COALESCE(p.prompts,false) AS prompts,
           CASE WHEN p.quiet_from IS NULL THEN NULL ELSE json_build_object('from',p.quiet_from,'to',p.quiet_to) END AS quiet
         FROM machines m LEFT JOIN phone_alerts p ON p.machine_id=m.id
         WHERE m.id=$1 AND m.account_id=$2 AND m.phone AND m.revoked_at IS NULL AND m.support_link_id IS NULL`,
        [path.data.id, account],
      )
    ).rows[0];
    return row ?? reply.code(404).send({ error: "Phone unavailable" });
  });

  app.post("/api/machines/:id/alerts", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    const body = choice.safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid request" });
    const { security, devices, people, prompts, quiet: hours } = body.data;
    // What happened before this choice is not sent after it.
    const saved = await pool.query(
      `INSERT INTO phone_alerts(machine_id,security,devices,people,quiet_from,quiet_to,time_zone,prompts)
       SELECT id,$3,$4,$5,$6::smallint,$7::smallint,COALESCE((SELECT name FROM pg_timezone_names WHERE name=$8 LIMIT 1),'UTC'),$9
       FROM machines WHERE id=$1 AND account_id=$2 AND phone AND revoked_at IS NULL AND support_link_id IS NULL
       ON CONFLICT (machine_id) DO UPDATE SET security=EXCLUDED.security,devices=EXCLUDED.devices,people=EXCLUDED.people,
         quiet_from=EXCLUDED.quiet_from,quiet_to=EXCLUDED.quiet_to,time_zone=EXCLUDED.time_zone,prompts=EXCLUDED.prompts,since=now()`,
      [
        path.data.id,
        account,
        security,
        devices,
        people,
        hours?.from ?? null,
        hours?.to ?? null,
        askedFrom(request).timeZone,
        prompts,
      ],
    );
    if (!saved.rowCount)
      return reply.code(404).send({ error: "Phone unavailable" });
    if (devices) await nothingNew(pool, account);
    return { ok: true };
  });
}
