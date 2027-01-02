import type { FastifyInstance } from "fastify";

/** Every cookie this server sets. */
const OURS = [
  "remote_session",
  "remote_ceremony",
  "remote_drive",
  "remote_signup",
] as const;

/**
 * In production every cookie carries the `__Host-` prefix: the browser then takes it only from this exact host, over
 * HTTPS, for the whole site, so another name under the same domain cannot plant one with the same name. The code
 * reads and writes each cookie by its plain name; this decides the name and path the browser sees.
 */
export function cookieNaming(production: boolean) {
  return {
    name: (base: (typeof OURS)[number]) =>
      production ? `__Host-${base}` : base,
    path: (path: string) => (production ? "/" : path),
  };
}

/** Reads the prefixed cookies under their plain names, and ignores any unprefixed one a browser still sends. */
export function readHostOnlyCookies(app: FastifyInstance, production: boolean) {
  if (!production) return;
  app.addHook("onRequest", async (request) => {
    const cookies = request.cookies as Record<string, string | undefined>;
    for (const base of OURS) {
      const value = cookies[`__Host-${base}`];
      delete cookies[base];
      if (value !== undefined) cookies[base] = value;
    }
  });
}
