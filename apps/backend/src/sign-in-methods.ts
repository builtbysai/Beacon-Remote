// Passkeys, Google and emailed links (ADR 0075). Each ends in the same browser session as a password does.
import { createHash, randomBytes, randomUUID } from "node:crypto";
import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import type { Pool } from "pg";
import {
  generateAuthenticationOptions,
  generateRegistrationOptions,
  verifyAuthenticationResponse,
  verifyRegistrationResponse,
  type AuthenticationResponseJSON,
  type RegistrationResponseJSON,
} from "@simplewebauthn/server";
import { z } from "zod";
import { requestedMail } from "./account-mail.js";
import type { Tell } from "./account-notices.js";
import { askedFrom } from "./asked-from.js";
import type { Config } from "./config.js";
import type { Google, GoogleIdentity } from "./google.js";
import type { Mailer } from "./mail.js";
import { NO_PASSWORD } from "./passwords.js";

const LINK_MINUTES = 15;
const LINK_GAP_SECONDS = 60;
const FRESH_MINUTES = 10;
const CEREMONY_MS = 10 * 60_000;
const MAX_CEREMONIES = 5000;
const MAX_PASSKEYS = 20;
const COOKIE = "remote_ceremony";

const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");
const token = z.string().regex(/^[A-Za-z0-9_-]{43}$/);
const secret = () => randomBytes(32).toString("base64url");

type Ceremony =
  | { kind: "passkey"; challenge: string; account: string | null }
  | {
      kind: "google";
      state: string;
      nonce: string;
      verifier: string;
      account: string | null;
    };

export function registerSignInMethods(
  app: FastifyInstance,
  pool: Pool,
  config: Config,
  mailer: Mailer | null,
  google: Google | null,
  /** Whether anyone may make an account, and whether today's limit leaves room. */
  signup: { open: boolean; room: () => Promise<boolean> },
  owner: (request: FastifyRequest) => Promise<string | null>,
  sameOrigin: (request: FastifyRequest) => boolean,
  mfa: {
    available: boolean;
    enabled: (account: string) => Promise<boolean>;
    challengeFor: (account: string) => string;
  },
  startSession: (accountId: string, request: FastifyRequest) => Promise<string>,
  setSessionCookie: (reply: FastifyReply, token: string) => void,
  tell: Tell,
) {
  const rpID = new URL(config.WEB_ORIGIN).hostname;
  const limit = (max: number, timeWindow = "1 minute") => ({
    config: { rateLimit: { max, timeWindow } },
  });

  // What a browser has started and not finished, by a cookie only that browser holds. One use, ten minutes, in memory:
  // a restart costs a second try.
  const ceremonies = new Map<string, Ceremony & { expires: number }>();
  function begin(reply: FastifyReply, ceremony: Ceremony) {
    const now = Date.now();
    for (const [key, entry] of ceremonies)
      if (entry.expires <= now) ceremonies.delete(key);
    if (ceremonies.size >= MAX_CEREMONIES)
      ceremonies.delete(ceremonies.keys().next().value!);
    const id = secret();
    ceremonies.set(digest(id), { ...ceremony, expires: now + CEREMONY_MS });
    reply.setCookie(COOKIE, id, {
      httpOnly: true,
      secure: config.NODE_ENV === "production",
      // Google sends the browser back from its own site, which a strict cookie would not survive.
      sameSite: "lax",
      path: "/api/auth",
      maxAge: CEREMONY_MS / 1000,
    });
  }
  function finish<K extends Ceremony["kind"]>(
    request: FastifyRequest,
    reply: FastifyReply,
    kind: K,
  ) {
    const id = request.cookies[COOKIE];
    if (!id) return null;
    reply.clearCookie(COOKIE, { path: "/api/auth" });
    const entry = ceremonies.get(digest(id));
    ceremonies.delete(digest(id));
    return entry && entry.kind === kind && entry.expires > Date.now()
      ? (entry as unknown as Extract<Ceremony, { kind: K }>)
      : null;
  }

  const fresh = async (request: FastifyRequest) =>
    Boolean(
      (
        await pool.query(
          "SELECT 1 FROM browser_sessions WHERE token_hash=$1 AND expires_at>now() AND authenticated_at>now()-make_interval(mins=>$2)",
          [digest(request.cookies.remote_session ?? ""), FRESH_MINUTES],
        )
      ).rowCount,
    );
  /** The signed-in account, only if this browser signed in within the last minutes; otherwise the error is sent. */
  async function recentOwner(request: FastifyRequest, reply: FastifyReply) {
    if (!sameOrigin(request)) {
      void reply.code(403).send({ error: "Origin rejected" });
      return null;
    }
    const account = await owner(request);
    if (!account) {
      void reply.code(401).send({ error: "Sign in required" });
      return null;
    }
    if (!(await fresh(request))) {
      void reply.code(403).send({ error: "Sign in again first" });
      return null;
    }
    return account;
  }

  /** Signs in after an emailed link or Google; two-step sign-in still asks for its code. */
  async function admit(
    request: FastifyRequest,
    reply: FastifyReply,
    account: string,
  ) {
    if (await mfa.enabled(account)) {
      // Two-step sign-in is on but unavailable (no SESSION_SECRET): refuse rather than
      // skipping the second factor. The Google caller maps this to its failure redirect.
      if (!mfa.available) {
        void reply.code(503);
        return { error: "Two-step sign-in is unavailable" };
      }
      return { mfaRequired: true, challenge: mfa.challengeFor(account) };
    }
    setSessionCookie(reply, await startSession(account, request));
    return { ok: true };
  }

  /**
   * The account for an address its owner just proved. An unconfirmed one was started by someone who never proved it,
   * so its password and sessions go: otherwise whoever typed the address first would share the account.
   */
  async function accountFor(email: string): Promise<string | null> {
    const found = await pool.query<{ id: string; email_verified: boolean }>(
      "SELECT id,email_verified FROM accounts WHERE email=$1 AND guest_expires_at IS NULL",
      [email],
    );
    const account = found.rows[0];
    if (account) {
      if (!account.email_verified) {
        await pool.query("DELETE FROM browser_sessions WHERE account_id=$1", [
          account.id,
        ]);
        await pool.query(
          "DELETE FROM email_verifications WHERE account_id=$1",
          [account.id],
        );
        await pool.query(
          "UPDATE accounts SET email_verified=true,password_hash=$2 WHERE id=$1 AND NOT email_verified",
          [account.id, NO_PASSWORD],
        );
      }
      return account.id;
    }
    if (!signup.open || !(await signup.room())) return null;
    const made = await pool.query<{ id: string }>(
      `INSERT INTO accounts(id,email,password_hash,email_verified) VALUES ($1,$2,$3,true)
       ON CONFLICT (email) DO NOTHING RETURNING id`,
      [randomUUID(), email, NO_PASSWORD],
    );
    return made.rows[0]?.id ?? null;
  }

  // --- Emailed link -------------------------------------------------------------------------------------------------
  app.post("/api/auth/link", limit(10, "1 hour"), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    if (!mailer)
      return reply.code(404).send({ error: "Email sign-in is not available" });
    const parsed = z
      .object({ email: z.email().max(254) })
      .strict()
      .safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const email = parsed.data.email.toLowerCase();
    try {
      const wanted = await pool.query<{ known: boolean; recent: boolean }>(
        `SELECT EXISTS (SELECT 1 FROM accounts WHERE email=$1 AND guest_expires_at IS NULL) AS known,
                EXISTS (SELECT 1 FROM signin_links WHERE email=$1 AND created_at>now()-make_interval(secs=>$2)) AS recent`,
        [email, LINK_GAP_SECONDS],
      );
      const { known, recent } = wanted.rows[0]!;
      // The answer is the same whether or not the address has an account.
      if (!recent && (known || (signup.open && (await signup.room())))) {
        const raw = secret();
        await pool.query("DELETE FROM signin_links WHERE expires_at<now()");
        await pool.query(
          "INSERT INTO signin_links(token_hash,email,expires_at) VALUES ($1,$2,now()+make_interval(mins=>$3))",
          [digest(raw), email, LINK_MINUTES],
        );
        await mailer.send({
          to: email,
          ...requestedMail("signin", {
            to: email,
            url: `${config.WEB_ORIGIN}/#login=${raw}`,
            minutes: LINK_MINUTES,
            from: askedFrom(request),
          }),
        });
      }
    } catch {
      return reply.code(503).send({ error: "We could not send the email." });
    }
    return reply.code(202).send({ ok: true });
  });

  app.post("/api/auth/link/use", limit(20), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const parsed = z.object({ token }).strict().safeParse(request.body);
    if (!parsed.success) return reply.code(400).send({ error: "Invalid link" });
    const used = await pool.query<{ email: string }>(
      "DELETE FROM signin_links WHERE token_hash=$1 AND expires_at>now() RETURNING email",
      [digest(parsed.data.token)],
    );
    const email = used.rows[0]?.email;
    const account = email ? await accountFor(email) : null;
    if (!email || !account)
      return reply.code(403).send({ error: "That link did not work" });
    // Any other link sent to this address ends with it.
    await pool.query("DELETE FROM signin_links WHERE email=$1", [email]);
    return admit(request, reply, account);
  });

  // --- Google -------------------------------------------------------------------------------------------------------
  app.post("/api/auth/google/start", limit(20), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    if (!google)
      return reply.code(404).send({ error: "Google sign-in is not available" });
    const parsed = z
      .object({ connect: z.boolean().optional() })
      .strict()
      .safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    let account: string | null = null;
    if (parsed.data.connect) {
      account = await recentOwner(request, reply);
      if (!account) return reply;
    }
    const [state, nonce, verifier] = [secret(), secret(), secret()];
    begin(reply, { kind: "google", state, nonce, verifier, account });
    return { url: google.address(state, nonce, verifier) };
  });

  // Never logged: the address carries Google's one-use code.
  app.get(
    "/api/auth/google/callback",
    { ...limit(20), logLevel: "silent" },
    async (request, reply) => {
      const back = (result: string) =>
        reply.redirect(`${config.WEB_ORIGIN}/#google=${result}`);
      const started = finish(request, reply, "google");
      const parsed = z
        .object({
          state: token,
          code: z.string().min(1).max(2048).optional(),
          error: z.string().max(200).optional(),
        })
        .safeParse(request.query);
      if (
        !google ||
        !started ||
        !parsed.success ||
        parsed.data.state !== started.state
      )
        return back("failed");
      if (!parsed.data.code) return back("cancelled");
      let person: GoogleIdentity;
      try {
        person = await google.identity(
          parsed.data.code,
          started.nonce,
          started.verifier,
        );
      } catch {
        return back("failed");
      }
      const linked = (
        await pool.query<{ id: string }>(
          "SELECT id FROM accounts WHERE google_subject=$1",
          [person.subject],
        )
      ).rows[0]?.id;
      if (started.account) {
        if (linked && linked !== started.account) return back("used");
        const changed = await pool.query(
          "UPDATE accounts SET google_subject=$2 WHERE id=$1 AND google_subject IS NULL",
          [started.account, person.subject],
        );
        if (changed.rowCount)
          void tell(
            started.account,
            "google-connected",
            [person.email],
            request,
          );
        return back(changed.rowCount || linked ? "connected" : "failed");
      }
      let account = linked ?? null;
      if (!account) {
        // Accounts are never joined by address alone (as in Beacon View): the owner signs in and connects Google.
        const known = await pool.query(
          "SELECT 1 FROM accounts WHERE email=$1 AND email_verified",
          [person.email],
        );
        if (known.rowCount) return back("connect-first");
        account = await accountFor(person.email);
        if (!account) return back("closed");
        await pool.query(
          "UPDATE accounts SET google_subject=$2 WHERE id=$1 AND google_subject IS NULL",
          [account, person.subject],
        );
      }
      const result = await admit(request, reply, account);
      return back(
        "challenge" in result
          ? `code&challenge=${encodeURIComponent(result.challenge!)}`
          : "error" in result
            ? "failed"
            : "ok",
      );
    },
  );

  // --- Passkeys -----------------------------------------------------------------------------------------------------
  app.post("/api/auth/passkey/options", limit(20), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    // No list of credentials: the browser offers the passkeys it has, and nothing is said about any account.
    const options = await generateAuthenticationOptions({
      rpID,
      userVerification: "required",
    });
    begin(reply, {
      kind: "passkey",
      challenge: options.challenge,
      account: null,
    });
    return options;
  });

  const credential = z.looseObject({ id: z.string().min(1).max(1400) });
  app.post(
    "/api/auth/passkey/login",
    { ...limit(20), bodyLimit: 16_384 },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const refuse = () =>
        reply.code(401).send({ error: "That passkey did not work" });
      const started = finish(request, reply, "passkey");
      const parsed = credential.safeParse(request.body);
      if (!started || started.account || !parsed.success) return refuse();
      const row = (
        await pool.query<{
          account_id: string;
          public_key: Buffer;
          counter: string;
          transports: string[];
        }>(
          "SELECT account_id,public_key,counter,transports FROM passkeys WHERE id=$1",
          [parsed.data.id],
        )
      ).rows[0];
      if (!row) return refuse();
      try {
        const result = await verifyAuthenticationResponse({
          response: parsed.data as unknown as AuthenticationResponseJSON,
          expectedChallenge: started.challenge,
          expectedOrigin: config.WEB_ORIGIN,
          expectedRPID: rpID,
          requireUserVerification: true,
          credential: {
            id: parsed.data.id,
            publicKey: new Uint8Array(row.public_key),
            counter: Number(row.counter),
            transports: row.transports,
          },
        });
        if (!result.verified) return refuse();
        await pool.query(
          "UPDATE passkeys SET counter=$2,last_used_at=now() WHERE id=$1",
          [parsed.data.id, result.authenticationInfo.newCounter],
        );
      } catch {
        return refuse();
      }
      // The device and its PIN, fingerprint or face are already two steps, so no authenticator code is asked.
      setSessionCookie(reply, await startSession(row.account_id, request));
      return { ok: true };
    },
  );

  app.post("/api/auth/passkey/new", limit(20), async (request, reply) => {
    const account = await recentOwner(request, reply);
    if (!account) return reply;
    const email = (
      await pool.query<{ email: string }>(
        "SELECT email FROM accounts WHERE id=$1",
        [account],
      )
    ).rows[0]!.email;
    const existing = await pool.query<{ id: string; transports: string[] }>(
      "SELECT id,transports FROM passkeys WHERE account_id=$1",
      [account],
    );
    if (existing.rows.length >= MAX_PASSKEYS)
      return reply.code(409).send({ error: "Too many passkeys" });
    const options = await generateRegistrationOptions({
      rpName: "Beacon Remote",
      rpID,
      userName: email,
      userID: new Uint8Array(Buffer.from(account.replaceAll("-", ""), "hex")),
      attestationType: "none",
      excludeCredentials: existing.rows,
      authenticatorSelection: {
        residentKey: "required",
        userVerification: "required",
      },
    });
    begin(reply, { kind: "passkey", challenge: options.challenge, account });
    return options;
  });

  app.post(
    "/api/auth/passkey/add",
    { ...limit(20), bodyLimit: 16_384 },
    async (request, reply) => {
      const account = await recentOwner(request, reply);
      if (!account) return reply;
      const started = finish(request, reply, "passkey");
      const parsed = z
        .object({
          name: z.string().trim().min(1).max(60),
          response: credential,
        })
        .strict()
        .safeParse(request.body);
      if (!started || started.account !== account || !parsed.success)
        return reply.code(400).send({ error: "Start again" });
      try {
        const result = await verifyRegistrationResponse({
          response: parsed.data.response as unknown as RegistrationResponseJSON,
          expectedChallenge: started.challenge,
          expectedOrigin: config.WEB_ORIGIN,
          expectedRPID: rpID,
          requireUserVerification: true,
        });
        if (!result.verified) throw new Error("Not verified");
        const made = result.registrationInfo.credential;
        await pool.query(
          "INSERT INTO passkeys(id,account_id,public_key,counter,transports,name) VALUES ($1,$2,$3,$4,$5,$6)",
          [
            made.id,
            account,
            Buffer.from(made.publicKey),
            made.counter,
            made.transports ?? [],
            parsed.data.name,
          ],
        );
      } catch {
        return reply.code(400).send({ error: "That passkey did not work" });
      }
      void tell(
        account,
        "passkey-added",
        [`Passkey “${parsed.data.name}”`],
        request,
      );
      return { ok: true };
    },
  );

  // --- What this account can sign in with ---------------------------------------------------------------------------
  async function methods(account: string) {
    const row = (
      await pool.query<{ password: boolean; google: boolean }>(
        "SELECT password_hash<>$2 AS password,google_subject IS NOT NULL AS google FROM accounts WHERE id=$1",
        [account, NO_PASSWORD],
      )
    ).rows[0]!;
    const passkeys = await pool.query<{
      id: string;
      name: string;
      createdAt: Date;
      lastUsedAt: Date | null;
    }>(
      `SELECT id,name,created_at AS "createdAt",last_used_at AS "lastUsedAt" FROM passkeys WHERE account_id=$1 ORDER BY created_at`,
      [account],
    );
    return {
      ...row,
      passkeys: passkeys.rows,
      email: Boolean(mailer),
      googleAvailable: Boolean(google),
    };
  }
  app.get("/api/auth/methods", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    return { ...(await methods(account)), recent: await fresh(request) };
  });
  app.post("/api/auth/methods/remove", limit(20), async (request, reply) => {
    const account = await recentOwner(request, reply);
    if (!account) return reply;
    const parsed = z
      .union([
        z.object({ google: z.literal(true) }).strict(),
        z.object({ passkey: z.string().min(1).max(1400) }).strict(),
      ])
      .safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const now = await methods(account);
    const ways =
      Number(now.password) +
      Number(now.google) +
      Number(now.email) +
      now.passkeys.length;
    if (ways <= 1)
      return reply.code(409).send({ error: "This is the only way to sign in" });
    if ("google" in parsed.data) {
      const removed = await pool.query(
        "UPDATE accounts SET google_subject=NULL WHERE id=$1 AND google_subject IS NOT NULL",
        [account],
      );
      if (removed.rowCount) void tell(account, "google-removed", [], request);
    } else {
      const removed = await pool.query<{ name: string }>(
        "DELETE FROM passkeys WHERE id=$1 AND account_id=$2 RETURNING name",
        [parsed.data.passkey, account],
      );
      if (removed.rows[0])
        void tell(
          account,
          "passkey-removed",
          [`Passkey “${removed.rows[0].name}”`],
          request,
        );
    }
    return { ok: true };
  });

  return { fresh };
}
