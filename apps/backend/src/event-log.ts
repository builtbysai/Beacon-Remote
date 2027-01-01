// The order in which things happened on the website and in a connection (ADR 0089), so a fault can be followed step by
// step. Only signed-in browsers write it, only the operator reads it, and it holds names of events, never content.
import type { FastifyInstance, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import { scrub } from "./error-reports.js";

const MOST_PER_DAY = 20_000;

const batch = z
  .object({
    visit: z.string().regex(/^[a-z0-9]{12}$/),
    events: z
      .array(
        z
          .object({
            /** How long ago, by the page's own clock: the two clocks need not agree. */
            ago: z.number().int().min(0).max(3_600_000),
            name: z.string().min(1).max(60),
            detail: z.string().max(160),
            times: z.number().int().min(1).max(1_000_000),
          })
          .strict(),
      )
      .min(1)
      .max(200),
  })
  .strict();

export function registerEventLog(
  app: FastifyInstance,
  pool: Pool,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
) {
  app.post(
    "/api/events",
    // Room for a full batch of the longest events the page sends.
    {
      config: { rateLimit: { max: 60, timeWindow: "1 minute" } },
      bodyLimit: 262_144,
    },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const parsed = batch.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Request failed" });
      const { visit, events } = parsed.data;
      await pool.query(
        `INSERT INTO event_log(account_id,visit,at,name,detail,times)
         SELECT $1,$2,now()-ago*interval '1 millisecond',name,detail,times
         FROM unnest($3::int[],$4::text[],$5::text[],$6::int[]) WITH ORDINALITY AS e(ago,name,detail,times,place)
         WHERE (SELECT count(*) FROM event_log WHERE account_id=$1 AND at>now()-interval '1 day')<$7
         ORDER BY place`,
        [
          account,
          visit,
          events.map((event) => event.ago),
          events.map((event) => scrub(event.name)),
          events.map((event) => scrub(event.detail)),
          events.map((event) => event.times),
          MOST_PER_DAY,
        ],
      );
      return reply.code(202).send({});
    },
  );
}
