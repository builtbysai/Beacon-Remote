// Saving to the person's own Google Drive (ADR 0099). The browser uploads straight to Google; this side only holds
// Google's permission and trades it for tokens that last an hour. No file and no file name passes through here.
import { cookieNaming } from "./cookie-names.js";
import { createHash, randomBytes } from "node:crypto";
import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import { z } from "zod";
import type { Config } from "./config.js";
import { keyFor, seal, unseal } from "./sealed.js";

/** Only files this app makes: it cannot see, list or change anything else in the person's Drive. */
export const DRIVE_SCOPE = "https://www.googleapis.com/auth/drive.file";
const COOKIE = "remote_drive" as const;
const CONSENT_MS = 10 * 60_000;
const MAX_CONSENTS = 1000;

const secret = () => randomBytes(32).toString("base64url");
const digest = (value: string) =>
  createHash("sha256").update(value).digest("base64url");
const answer = z.object({
  access_token: z.string().min(1).max(4096),
  expires_in: z.number().positive(),
  refresh_token: z.string().min(1).max(2048).optional(),
  scope: z.string().max(2000).optional(),
});

type Consent = {
  account: string;
  state: string;
  verifier: string;
  expires: number;
};

export function registerDrive(
  app: FastifyInstance,
  pool: Pool,
  config: Config,
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  send: typeof fetch = fetch,
) {
  const cookies = cookieNaming(config.NODE_ENV === "production");
  const id = config.GOOGLE_CLIENT_ID;
  const password = config.GOOGLE_CLIENT_SECRET;
  const available = Boolean(
    config.GOOGLE_DRIVE_ENABLED && id && password && config.SESSION_SECRET,
  );
  const key = config.SESSION_SECRET
    ? keyFor(config.SESSION_SECRET, "beacon-remote-drive")
    : null;
  const callback = `${config.WEB_ORIGIN}/api/drive/callback`;
  const limit = (max: number) => ({
    config: { rateLimit: { max, timeWindow: "1 minute" } },
  });

  const ask = (body: Record<string, string>) =>
    send("https://oauth2.googleapis.com/token", {
      method: "POST",
      body: new URLSearchParams({
        client_id: id!,
        client_secret: password!,
        ...body,
      }),
      signal: AbortSignal.timeout(10_000),
    });
  // Best effort: the permission is forgotten here either way.
  const revoke = async (token: string) => {
    await send("https://oauth2.googleapis.com/revoke", {
      method: "POST",
      body: new URLSearchParams({ token }),
      signal: AbortSignal.timeout(10_000),
    }).catch(() => undefined);
  };
  /** Forgets the permission and takes it back at Google. */
  async function forget(account: string) {
    const row = (
      await pool.query<{ refresh_token: Buffer }>(
        "DELETE FROM drive_connections WHERE account_id=$1 RETURNING refresh_token",
        [account],
      )
    ).rows[0];
    if (!row || !key) return;
    try {
      await revoke(unseal(key, row.refresh_token).toString());
    } catch {
      // Sealed under an earlier key: nothing left to take back from here.
    }
  }

  // Asked for and not answered yet, by a cookie only that browser holds: nobody can connect their Drive to another
  // person's account. One use, ten minutes, in memory.
  const consents = new Map<string, Consent>();
  const waiting = (account: string) => {
    const now = Date.now();
    for (const [name, consent] of consents)
      if (consent.expires <= now) consents.delete(name);
    return [...consents.values()].some((entry) => entry.account === account);
  };

  async function signedIn(request: FastifyRequest, reply: FastifyReply) {
    if (request.method !== "GET" && !sameOrigin(request)) {
      void reply.code(403).send({ error: "Origin rejected" });
      return null;
    }
    const account = await owner(request);
    if (!account) {
      void reply.code(401).send({ error: "Sign in required" });
      return null;
    }
    if (request.method !== "GET" && !available) {
      void reply.code(404).send({ error: "Google Drive is not available" });
      return null;
    }
    return account;
  }

  app.get("/api/drive", async (request, reply) => {
    const account = await signedIn(request, reply);
    if (!account) return reply;
    const row = await pool.query(
      "SELECT 1 FROM drive_connections WHERE account_id=$1",
      [account],
    );
    return {
      available,
      connected: available && Boolean(row.rowCount),
      waiting: waiting(account),
    };
  });

  app.post("/api/drive/connect", limit(10), async (request, reply) => {
    const account = await signedIn(request, reply);
    if (!account) return reply;
    waiting(account);
    for (const [name, consent] of consents)
      if (consent.account === account) consents.delete(name);
    if (consents.size >= MAX_CONSENTS)
      consents.delete(consents.keys().next().value!);
    const [cookie, state, verifier] = [secret(), secret(), secret()];
    consents.set(digest(cookie), {
      account,
      state,
      verifier,
      expires: Date.now() + CONSENT_MS,
    });
    reply.setCookie(cookies.name(COOKIE), cookie, {
      httpOnly: true,
      secure: config.NODE_ENV === "production",
      // Google sends the browser back from its own site, which a strict cookie would not survive.
      sameSite: "lax",
      path: cookies.path("/api/drive"),
      maxAge: CONSENT_MS / 1000,
    });
    const url = new URL("https://accounts.google.com/o/oauth2/v2/auth");
    url.search = new URLSearchParams({
      client_id: id!,
      redirect_uri: callback,
      response_type: "code",
      scope: DRIVE_SCOPE,
      state,
      code_challenge: digest(verifier),
      code_challenge_method: "S256",
      // Google only gives a lasting permission when it asks again.
      access_type: "offline",
      prompt: "consent select_account",
    }).toString();
    return { url: url.href };
  });

  // Never logged: the address carries Google's one-use code. Shown in the small window the consent opened in.
  app.get(
    "/api/drive/callback",
    { ...limit(20), logLevel: "silent" },
    async (request, reply) => {
      const say = (text: string) =>
        reply
          .type("text/html; charset=utf-8")
          .send(
            `<!doctype html><html lang="en"><meta name="viewport" content="width=device-width"><title>Beacon Remote</title><p>${text} You can close this window.</p></html>`,
          );
      const cookie = request.cookies[COOKIE];
      reply.clearCookie(cookies.name(COOKIE), {
        path: cookies.path("/api/drive"),
      });
      const consent = cookie ? consents.get(digest(cookie)) : undefined;
      const asked = z
        .object({
          state: z.string().length(43),
          code: z.string().min(1).max(2048).optional(),
        })
        .safeParse(request.query);
      if (
        !available ||
        !consent ||
        consent.expires <= Date.now() ||
        !asked.success ||
        asked.data.state !== consent.state
      )
        return say("Google Drive was not connected.");
      try {
        if (!asked.data.code) return say("Google Drive was not connected.");
        const response = await ask({
          redirect_uri: callback,
          grant_type: "authorization_code",
          code: asked.data.code,
          code_verifier: consent.verifier,
        });
        if (!response.ok) throw new Error("Google refused");
        const given = answer.parse(await response.json());
        // The person can leave the box for Drive unticked on Google's page.
        if (
          !given.refresh_token ||
          !given.scope?.split(" ").includes(DRIVE_SCOPE)
        ) {
          await revoke(given.refresh_token ?? given.access_token);
          return say("Google Drive was not connected: saving was not allowed.");
        }
        await pool.query(
          `INSERT INTO drive_connections(account_id,refresh_token) VALUES ($1,$2)
           ON CONFLICT (account_id) DO UPDATE SET refresh_token=$2,connected_at=now()`,
          [consent.account, seal(key!, Buffer.from(given.refresh_token))],
        );
        return say("Google Drive is connected.");
      } catch {
        return say("Google Drive was not connected.");
      } finally {
        // Last, so the page that waits never sees "answered" before the answer is kept.
        consents.delete(digest(cookie!));
      }
    },
  );

  /** A token for the next hour, for this person's own browser. */
  app.post("/api/drive/token", limit(30), async (request, reply) => {
    const account = await signedIn(request, reply);
    if (!account) return reply;
    const row = (
      await pool.query<{ refresh_token: Buffer }>(
        "SELECT refresh_token FROM drive_connections WHERE account_id=$1",
        [account],
      )
    ).rows[0];
    const gone = async () => {
      if (row)
        await pool.query(
          "DELETE FROM drive_connections WHERE account_id=$1 AND refresh_token=$2",
          [account, row.refresh_token],
        );
      return reply.code(409).send({ error: "Connect Google Drive again" });
    };
    if (!row) return gone();
    let kept: string;
    try {
      kept = unseal(key!, row.refresh_token).toString();
    } catch {
      return gone();
    }
    let response: Response;
    try {
      response = await ask({
        grant_type: "refresh_token",
        refresh_token: kept,
      });
    } catch {
      return reply.code(503).send({ error: "Google did not answer" });
    }
    if (!response.ok) {
      const said = (await response.json().catch(() => null)) as {
        error?: unknown;
      } | null;
      // Taken back at Google, or too old. Anything else is Google's trouble or ours, and the permission stays.
      return said?.error === "invalid_grant"
        ? gone()
        : reply.code(503).send({ error: "Google did not answer" });
    }
    const given = answer.safeParse(await response.json().catch(() => null));
    if (!given.success)
      return reply.code(503).send({ error: "Google did not answer" });
    return {
      token: given.data.access_token,
      expiresInSeconds: given.data.expires_in,
    };
  });

  app.post("/api/drive/disconnect", limit(10), async (request, reply) => {
    const account = await signedIn(request, reply);
    if (!account) return reply;
    await forget(account);
    return { ok: true };
  });

  return { forget };
}
