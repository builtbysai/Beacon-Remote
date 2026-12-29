// ADR 0097: the owner's choice that one person may answer administrator prompts on one computer. This records the choice
// and nothing else: no connection reads it yet, and the computer has to agree itself before one may.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import type { Tell } from "./account-notices.js";

export function registerPersonAdministrator(
  app: FastifyInstance,
  pool: Pool,
  enabled: boolean,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  fresh: (request: FastifyRequest) => Promise<boolean>,
  tell: Tell,
) {
  app.post(
    "/api/relationships/:id/administrator",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const path = z.object({ id: z.uuid() }).safeParse(request.params);
      const body = z
        .strictObject({ allowed: z.boolean() })
        .safeParse(request.body);
      if (!path.success || !body.success)
        return reply.code(400).send({ error: "Invalid support access" });
      const { allowed } = body.data;
      // Taking it away needs neither the switch nor a new sign-in.
      if (allowed && !enabled)
        return reply.code(503).send({ error: "Not available" });
      if (allowed && !(await fresh(request)))
        return reply.code(403).send({ error: "Sign in again first" });
      // Only somebody who may already do everything else there, and never through a team, which has many computers.
      const changed = await pool.query<{
        machine_id: string;
        name: string;
        helper: string;
      }>(
        `WITH changed AS (
           UPDATE support_relationships r SET may_admin=$3 FROM machines m
           WHERE r.id=$1 AND m.id=r.machine_id AND m.account_id=$2 AND m.revoked_at IS NULL AND r.revoked_at IS NULL
             AND r.may_admin<>$3
             AND (NOT $3 OR (r.expires_at>now() AND r.team_member_id IS NULL AND r.capability='desktop:control' AND r.tools IS NULL))
           RETURNING r.machine_id,m.name,(SELECT email FROM accounts WHERE id=r.helper_account_id) AS helper),
         noted AS (
           INSERT INTO audit_events(account_id,machine_id,action) SELECT $2,machine_id,$4 FROM changed)
         SELECT * FROM changed`,
        [
          path.data.id,
          account,
          allowed,
          `support.administrator.${allowed ? "allowed" : "removed"}`,
        ],
      );
      const row = changed.rows[0];
      if (!row)
        return reply.code(409).send({ error: "Support access unavailable" });
      if (allowed)
        void tell(
          account,
          "helper-administrator",
          [row.helper, row.name],
          request,
        );
      return { ok: true };
    },
  );
}
