// Crashes and errors of the website, this server and the Windows programs (ADR 0085). A report says what failed and
// where in the program, never who, on which computer or with what content: `scrub` takes out anything that could.
import { createHash } from "node:crypto";
import type { FastifyInstance } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";

/** More kinds than this and new ones are dropped until old ones are cleared: anybody can send a report. */
const MOST_KINDS = 2000;

const report = z
  .object({
    source: z.enum(["web", "app", "sign-in", "sharing"]),
    /** `ended`: why a connection ended, counted. */
    kind: z.enum(["crash", "error", "ended"]),
    build: z.string().max(60),
    message: z.string().min(1).max(300),
    place: z.string().max(2000),
  })
  .strict();
export type ErrorReport = Omit<z.infer<typeof report>, "source"> & {
  source: z.infer<typeof report>["source"] | "server";
};

/** The senders clean up too; this is the check that does not depend on them. */
export function scrub(text: string): string {
  return (
    text
      // eslint-disable-next-line no-control-regex
      .replace(/[\u0000-\u0009\u000b-\u001f\u007f]/g, " ")
      .replace(/[^\s@"'<>()]+@[^\s@"'<>()]+\.[^\s@"'<>()]+/g, "<email>")
      .replace(/([\\/](?:Users|home)[\\/])[^\\/\r\n]+/gi, "$1<user>")
      .replace(/[?#][^\s:)]*/g, "")
      .replace(
        /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi,
        "<id>",
      )
      .replace(/\b\d{1,3}(?:\.\d{1,3}){3}\b/g, "<address>")
      .replace(/[A-Za-z0-9+/_-]{32,}={0,2}/g, (long) =>
        // Paths of the program itself are long too, and are the point of the report.
        /[\\/]/.test(long) && !/[0-9+=]/.test(long) ? long : "<long value>",
      )
  );
}

export async function recordError(pool: Pool, error: ErrorReport) {
  const message = scrub(error.message).slice(0, 300);
  const place = scrub(error.place).slice(0, 2000);
  // The Windows programs send their whole commit; its start names it, and in full it would look like a secret.
  const build = /^[0-9a-f]{40}$/.test(error.build)
    ? error.build.slice(0, 12)
    : scrub(error.build).slice(0, 60);
  const fingerprint = createHash("sha256")
    .update(
      [
        error.source,
        error.kind,
        build,
        message,
        place.split("\n").slice(0, 3).join("\n"),
      ].join("\0"),
    )
    .digest("hex");
  await pool.query(
    `INSERT INTO error_reports(fingerprint,source,kind,build,message,place)
     SELECT $1,$2,$3,$4,$5,$6
     WHERE (SELECT count(*) FROM error_reports)<$7
       OR EXISTS (SELECT FROM error_reports WHERE fingerprint=$1)
     ON CONFLICT (fingerprint) DO UPDATE SET times=least(error_reports.times,2000000000)+1,last_at=now()`,
    [fingerprint, error.source, error.kind, build, message, place, MOST_KINDS],
  );
}

/** This server's own failure: its type and the lines it passed. The message may quote what was sent, so it stays out. */
export function serverFailure(error: unknown, where: string): ErrorReport {
  const failure = error instanceof Error ? error : new Error("not an error");
  const code = (failure as { code?: unknown }).code;
  return {
    source: "server",
    kind: "error",
    build: "",
    message: `${failure.name}${typeof code === "string" ? ` ${code}` : ""} in ${where}`,
    place: (failure.stack ?? "")
      .split("\n")
      .filter((line) => /^\s+at /.test(line))
      .slice(0, 12)
      .join("\n"),
  };
}

export function registerErrorReports(
  app: FastifyInstance,
  pool: Pool,
  webOrigin: string,
) {
  app.post(
    "/api/error-reports",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = report.safeParse(request.body);
      const origin = request.headers.origin;
      // The website says where it is; the Windows programs send no origin. Another site's page is refused.
      if (
        !parsed.success ||
        (parsed.data.source === "web"
          ? origin !== webOrigin
          : origin !== undefined)
      )
        return reply.code(400).send({ error: "Request failed" });
      await recordError(pool, parsed.data);
      return reply.code(202).send({});
    },
  );
}
