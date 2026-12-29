// Emails the owner when something about the account changes, and keeps what was said so "This wasn't me" opens that change.
import { randomUUID } from "node:crypto";
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import { NOTICES, noticeMail, type NoticeKind } from "./account-mail.js";
import { askedFrom } from "./asked-from.js";
import type { Mailer } from "./mail.js";

export type Tell = (
  account: string,
  kind: NoticeKind,
  detail?: string[],
  /** The owner's browser. Left out when a computer asked. */
  request?: FastifyRequest,
  /** Already committed atomically with the account change. */
  existingNotice?: string,
) => Promise<void>;

export function createTell(
  pool: Pool,
  mailer: Mailer | null,
  origin: string,
  failed: (error: unknown) => void,
  /** The notice is in the list: phones may want to show it. */
  listed: (account: string) => Promise<unknown> = async () => undefined,
): Tell {
  // The change itself has already happened: nothing here may undo it or turn its answer into an error.
  return async (account, kind, detail = [], request, existingNotice) => {
    try {
      const from = request
        ? askedFrom(request)
        : { browser: null, timeZone: null };
      const shown = detail.map((line) =>
        line.replace(/[\p{Cc}\p{Cf}]/gu, "").slice(0, 200),
      );
      const id = existingNotice ?? randomUUID();
      const owner = (
        await pool.query<{
          email: string;
          optional_mail: boolean;
          time_zone: string | null;
          at: Date;
        }>(
          `WITH made AS (
             INSERT INTO account_notices(id,account_id,kind,detail,browser) SELECT $1,$2,$3,$4,$5 WHERE NOT $6::boolean
             RETURNING created_at), persisted AS (SELECT created_at FROM made UNION ALL SELECT created_at FROM account_notices WHERE $6 AND id=$1 AND account_id=$2 AND kind=$3)
           SELECT a.email,a.optional_mail,made.created_at AS at,
             (SELECT time_zone FROM browser_sessions WHERE account_id=a.id AND time_zone IS NOT NULL
              ORDER BY authenticated_at DESC LIMIT 1) AS time_zone
           FROM accounts a,persisted made WHERE a.id=$2 AND a.guest_expires_at IS NULL`,
          [id, account, kind, shown, from.browser, !!existingNotice],
        )
      ).rows[0];
      if (owner) void listed(account).catch(failed);
      if (!owner || !mailer || "silent" in NOTICES[kind]) return;
      if ("optional" in NOTICES[kind] && !owner.optional_mail) return;
      await mailer.send({
        to: owner.email,
        ...noticeMail(kind, {
          id,
          to: owner.email,
          origin,
          at: owner.at,
          detail: shown,
          from: { ...from, timeZone: from.timeZone ?? owner.time_zone },
        }),
      });
    } catch (error) {
      failed(error);
    }
  };
}

export function registerAccountNotices(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
) {
  // Only for the account it belongs to: the id in an email is not a key to anything.
  app.get("/api/account/notices/:id", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    if (!path.success) return reply.code(400).send({ error: "Invalid notice" });
    const row = (
      await pool.query<{ kind: NoticeKind }>(
        `SELECT kind,detail,browser,created_at AS "at" FROM account_notices WHERE id=$1 AND account_id=$2`,
        [path.data.id, account],
      )
    ).rows[0];
    if (!row) return reply.code(404).send({ error: "Notice unavailable" });
    return { ...row, title: NOTICES[row.kind].title };
  });

  app.get("/api/account/mail", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const row = await pool.query<{ optional: boolean }>(
      "SELECT optional_mail AS optional FROM accounts WHERE id=$1",
      [account],
    );
    return row.rows[0]!;
  });
  app.post("/api/account/mail", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const body = z
      .strictObject({ optional: z.boolean() })
      .safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid request" });
    await pool.query("UPDATE accounts SET optional_mail=$2 WHERE id=$1", [
      account,
      body.data.optional,
    ]);
    return { ok: true };
  });
}
