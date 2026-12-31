import { createHash } from "node:crypto";
import type { FastifyRequest } from "fastify";
import type { Pool } from "pg";

/** How recently a browser must have signed in for acts that add lasting access (ADR 0075). */
export const FRESH_MINUTES = 10;

export type Fresh = (request: FastifyRequest) => Promise<boolean>;

/** Whether this browser's session was signed in within the last few minutes, not merely still live. */
export function createFresh(pool: Pool): Fresh {
  return async (request) =>
    Boolean(
      (
        await pool.query(
          "SELECT 1 FROM browser_sessions WHERE token_hash=$1 AND expires_at>now() AND authenticated_at>now()-make_interval(mins=>$2)",
          [
            createHash("sha256")
              .update(request.cookies.remote_session ?? "")
              .digest("hex"),
            FRESH_MINUTES,
          ],
        )
      ).rowCount,
    );
}
