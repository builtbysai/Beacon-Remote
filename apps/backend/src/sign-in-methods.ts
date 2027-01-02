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
  type AuthenticatorTransport,
  type RegistrationResponseJSON,
} from "@simplewebauthn/server";
import { z } from "zod";
import { requestedMail } from "./account-mail.js";
import type { Tell } from "./account-notices.js";
import { askedFrom } from "./asked-from.js";
import type { Config } from "./config.js";
import type { Google, GoogleIdentity } from "./google.js";
import type { Mailer } from "./mail.js";
import { cookieNaming } from "./cookie-names.js";
import { createFresh } from "./fresh.js";
import { withAddressLock } from "./address-lock.js";
import { NO_PASSWORD } from "./passwords.js";

const LINK_MINUTES = 15;
const LINK_GAP_SECONDS = 60;
const CEREMONY_MS = 10 * 60_000;
const MAX_CEREMONIES = 5000;
const MAX_PASSKEYS = 20;
const COOKIE = "remote_ceremony" as const;

const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");
const token = z.string().regex(/^[A-Za-z0-9_-]{43}$/);
const secret = () => randomBytes(32).toString("base64url");

type Ceremony =
  | { kind: "passkey"; challenge: string; account: string | null }
  | { kind: "confirm"; challenge: string; account: string }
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
    challengeFor: (account: string) => Promise<string>;
  },
  startSession: (accountId: string, request: FastifyRequest) => Promise<string>,
  setSessionCookie: (reply: FastifyReply, token: string) => void,
  tell: Tell,
) {
  const cookies = cookieNaming(config.NODE_ENV === "production");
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
    reply.setCookie(cookies.name(COOKIE), id, {
      httpOnly: true,
      secure: config.NODE_ENV === "production",
      // Google sends the browser back from its own site, which a strict cookie would not survive.
      sameSite: "lax",
      path: cookies.path("/api/auth"),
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
    reply.clearCookie(cookies.name(COOKIE), {
      path: cookies.path("/api/auth"),
    });
    const entry = ceremonies.get(digest(id));
    ceremonies.delete(digest(id));
    return entry && entry.kind === kind && entry.expires > Date.now()
      ? (entry as unknown as Extract<Ceremony, { kind: K }>)
      : null;
  }

  const fresh = createFresh(pool);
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
    if (mfa.available && (await mfa.enabled(account)))
      return { mfaRequired: true, challenge: await mfa.challengeFor(account) };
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
      await withAddressLock(pool, "signin-link", email, async (client) => {
        const wanted = await client.query<{ known: boolean; recent: boolean }>(
          `SELECT EXISTS (SELECT 1 FROM accounts WHERE email=$1 AND guest_expires_at IS NULL) AS known,
                  EXISTS (SELECT 1 FROM signin_links WHERE email=$1 AND created_at>now()-make_interval(secs=>$2)) AS recent`,
          [email, LINK_GAP_SECONDS],
        );
        const { known, recent } = wanted.rows[0]!;
        // The answer is the same whether or not the address has an account.
        if (!recent && (known || (signup.open && (await signup.room())))) {
          const raw = secret();
          await client.query("DELETE FROM signin_links WHERE expires_at<now()");
          await client.query(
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
      });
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
          : "ok",
      );
    },
  );

  // --- Passkeys -----------------------------------------------------------------------------------------------------
  /** The WebAuthn user handle given to this account's passkeys: its id without dashes, as bytes. */
  const handleOf = (account: string) =>
    Buffer.from(account.replaceAll("-", ""), "hex");
  /**
   * The browser said it made this answer for this page itself, not inside another site's frame (as Beacon View checks).
   * The library checks the signed origin and type.
   */
  function topLevel(clientDataJSON: string): boolean {
    try {
      const data: unknown = JSON.parse(
        Buffer.from(clientDataJSON, "base64url").toString("utf8"),
      );
      if (!data || typeof data !== "object" || Array.isArray(data))
        return false;
      const said = data as { crossOrigin?: unknown; topOrigin?: unknown };
      return (
        (said.crossOrigin === undefined || said.crossOrigin === false) &&
        (said.topOrigin === undefined || said.topOrigin === config.WEB_ORIGIN)
      );
    } catch {
      return false;
    }
  }
  const credential = z.looseObject({ id: z.string().min(1).max(1400) });
  const assertion = z.looseObject({
    id: z.string().min(1).max(1400),
    rawId: z.string().min(1).max(1400),
    type: z.literal("public-key"),
    response: z.looseObject({
      clientDataJSON: z.string().min(1).max(8192),
      authenticatorData: z.string().min(1).max(8192),
      signature: z.string().min(1).max(8192),
      userHandle: z.string().max(128).optional(),
    }),
  });
  /**
   * The account a passkey answer proves, or null. One use of the challenge (the ceremony is already spent), the page's
   * own origin and host, the person verified, the handle of the passkey's own account, and a counter that only moves
   * forward, taken in one step so two copies of one answer cannot both pass.
   */
  async function provenBy(
    body: unknown,
    challenge: string,
    only: string | null,
  ): Promise<string | null> {
    const parsed = assertion.safeParse(body);
    if (
      !parsed.success ||
      parsed.data.id !== parsed.data.rawId ||
      !topLevel(parsed.data.response.clientDataJSON)
    )
      return null;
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
    if (!row || (only !== null && row.account_id !== only)) return null;
    // Signing in names nobody beforehand, so the passkey must say whose it is; confirming may leave that out.
    const handle = parsed.data.response.userHandle;
    if (
      (only === null && !handle) ||
      (handle && handle !== handleOf(row.account_id).toString("base64url"))
    )
      return null;
    try {
      const result = await verifyAuthenticationResponse({
        response: parsed.data as unknown as AuthenticationResponseJSON,
        expectedChallenge: challenge,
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
      if (!result.verified || !result.authenticationInfo.userVerified)
        return null;
      const moved = await pool.query(
        "UPDATE passkeys SET counter=$2,last_used_at=now() WHERE id=$1 AND counter=$3",
        [parsed.data.id, result.authenticationInfo.newCounter, row.counter],
      );
      return moved.rowCount ? row.account_id : null;
    } catch {
      return null;
    }
  }

  // Sign-in challenges, by the challenge itself, not by the browser's one ceremony cookie: every open sign-in page offers
  // passkeys in its address field, and one tab must not undo another's challenge (or a trip to Google). Each works once,
  // for ten minutes; the signed answer names it, and only this server made it.
  const signins = new Map<string, number>();
  function offer(challenge: string) {
    const now = Date.now();
    for (const [key, until] of signins) if (until <= now) signins.delete(key);
    if (signins.size >= MAX_CEREMONIES)
      signins.delete(signins.keys().next().value!);
    signins.set(challenge, now + CEREMONY_MS);
  }
  function claim(clientDataJSON: unknown): string | null {
    try {
      const said: unknown = JSON.parse(
        Buffer.from(String(clientDataJSON), "base64url").toString("utf8"),
      );
      const challenge = (said as { challenge?: unknown })?.challenge;
      if (typeof challenge !== "string") return null;
      const until = signins.get(challenge);
      signins.delete(challenge);
      return until && until > Date.now() ? challenge : null;
    } catch {
      return null;
    }
  }

  app.post("/api/auth/passkey/options", limit(20), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    // No list of credentials: the browser offers the passkeys it has, and nothing is said about any account. The same
    // options serve the passkeys offered in the address field (autofill) and the browser's own window.
    const options = await generateAuthenticationOptions({
      rpID,
      userVerification: "required",
    });
    offer(options.challenge);
    reply.header("cache-control", "no-store");
    return options;
  });

  app.post(
    "/api/auth/passkey/login",
    { ...limit(20), bodyLimit: 16_384 },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const challenge = claim(
        (request.body as { response?: { clientDataJSON?: unknown } } | null)
          ?.response?.clientDataJSON,
      );
      const account = challenge
        ? await provenBy(request.body, challenge, null)
        : null;
      if (!account)
        return reply.code(401).send({ error: "That passkey did not work" });
      // The device and its PIN, fingerprint or face are already two steps, so no authenticator code is asked.
      setSessionCookie(reply, await startSession(account, request));
      return { ok: true };
    },
  );

  // Proving again with a passkey, instead of signing out and in, before adding or removing a way to sign in (as in
  // Beacon View). This browser gets a new, just-signed-in session, as a passkey sign-in would give it.
  app.post(
    "/api/auth/passkey/confirm/options",
    limit(20),
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const mine = await pool.query<{ id: string; transports: string[] }>(
        "SELECT id,transports FROM passkeys WHERE account_id=$1",
        [account],
      );
      if (!mine.rows.length)
        return reply.code(404).send({ error: "No passkey to confirm with" });
      const options = await generateAuthenticationOptions({
        rpID,
        userVerification: "required",
        allowCredentials: mine.rows.map((row) => ({
          id: row.id,
          transports: row.transports as AuthenticatorTransport[],
        })),
      });
      begin(reply, { kind: "confirm", challenge: options.challenge, account });
      reply.header("cache-control", "no-store");
      return options;
    },
  );
  app.post(
    "/api/auth/passkey/confirm",
    { ...limit(20), bodyLimit: 16_384 },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const started = finish(request, reply, "confirm");
      const proven =
        started && started.account === account
          ? await provenBy(request.body, started.challenge, account)
          : null;
      if (proven !== account)
        return reply.code(401).send({ error: "That passkey did not work" });
      // A new token for the session, as after any sign-in: a copy of the old cookie elsewhere gains nothing from this.
      // The browser keeps its approval by its computers (viewer key) and the session's end; the old token goes unless a
      // connection at a computer's sign-in screen still stands on it.
      const renewedToken = secret();
      const from = digest(request.cookies.remote_session ?? "");
      const renewed = await pool.query(
        `INSERT INTO browser_sessions(token_hash,account_id,expires_at,browser,time_zone,viewer_key)
         SELECT $3,account_id,expires_at,browser,time_zone,viewer_key FROM browser_sessions
         WHERE token_hash=$1 AND account_id=$2 AND expires_at>now()`,
        [from, account, digest(renewedToken)],
      );
      if (!renewed.rowCount)
        return reply.code(401).send({ error: "Sign in required" });
      await pool.query(
        `DELETE FROM browser_sessions b WHERE b.token_hash=$1
         AND NOT EXISTS (SELECT 1 FROM signin_leases s WHERE s.browser_token_hash=b.token_hash AND s.ended_at IS NULL)`,
        [from],
      );
      setSessionCookie(reply, renewedToken);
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
      userID: new Uint8Array(handleOf(account)),
      attestationType: "none",
      excludeCredentials: existing.rows.map((row) => ({
        id: row.id,
        transports: row.transports as AuthenticatorTransport[],
      })),
      authenticatorSelection: {
        residentKey: "required",
        userVerification: "required",
      },
    });
    begin(reply, { kind: "passkey", challenge: options.challenge, account });
    reply.header("cache-control", "no-store");
    return options;
  });

  const passkeyName = z.string().trim().min(1).max(60);
  app.post(
    "/api/auth/passkey/add",
    { ...limit(20), bodyLimit: 16_384 },
    async (request, reply) => {
      const account = await recentOwner(request, reply);
      if (!account) return reply;
      const started = finish(request, reply, "passkey");
      const parsed = z
        .object({ name: passkeyName, response: credential })
        .strict()
        .safeParse(request.body);
      if (!started || started.account !== account || !parsed.success)
        return reply.code(400).send({ error: "Start again" });
      const response = parsed.data.response as { rawId?: unknown };
      if (
        response.rawId !== parsed.data.response.id ||
        !topLevel(
          String(
            (parsed.data.response.response as { clientDataJSON?: unknown })
              ?.clientDataJSON ?? "",
          ),
        )
      )
        return reply.code(400).send({ error: "That passkey did not work" });
      try {
        const result = await verifyRegistrationResponse({
          response: parsed.data.response as unknown as RegistrationResponseJSON,
          expectedChallenge: started.challenge,
          expectedOrigin: config.WEB_ORIGIN,
          expectedRPID: rpID,
          requireUserVerification: true,
        });
        if (!result.verified || !result.registrationInfo.userVerified)
          throw new Error("Not verified");
        const made = result.registrationInfo.credential;
        // Not above the limit even when two browsers add one at once: the account's row is held while counting.
        const client = await pool.connect();
        let added = false;
        try {
          await client.query("BEGIN");
          await client.query("SELECT 1 FROM accounts WHERE id=$1 FOR UPDATE", [
            account,
          ]);
          added = Boolean(
            (
              await client.query(
                `INSERT INTO passkeys(id,account_id,public_key,counter,transports,name)
                 SELECT $1,$2,$3,$4,$5,$6 WHERE (SELECT count(*) FROM passkeys WHERE account_id=$2) < $7`,
                [
                  made.id,
                  account,
                  Buffer.from(made.publicKey),
                  made.counter,
                  made.transports ?? [],
                  parsed.data.name,
                  MAX_PASSKEYS,
                ],
              )
            ).rowCount,
          );
          await client.query("COMMIT");
        } catch (failure) {
          await client.query("ROLLBACK").catch(() => undefined);
          throw failure;
        } finally {
          client.release();
        }
        if (!added) return reply.code(409).send({ error: "Too many passkeys" });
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

  // A new name changes no access, so a live session may give it.
  app.post("/api/auth/passkey/rename", limit(30), async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const parsed = z
      .object({ passkey: z.string().min(1).max(1400), name: passkeyName })
      .strict()
      .safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid request" });
    const renamed = await pool.query(
      "UPDATE passkeys SET name=$3 WHERE id=$1 AND account_id=$2",
      [parsed.data.passkey, account, parsed.data.name],
    );
    if (!renamed.rowCount)
      return reply.code(404).send({ error: "Passkey not found" });
    return { ok: true };
  });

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
    // Someone else's passkey is not found here, the same as one that never was.
    if (
      "passkey" in parsed.data &&
      !(
        await pool.query(
          "SELECT 1 FROM passkeys WHERE id=$1 AND account_id=$2",
          [parsed.data.passkey, account],
        )
      ).rowCount
    )
      return reply.code(404).send({ error: "Passkey not found" });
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
      if (!removed.rows[0])
        return reply.code(404).send({ error: "Passkey not found" });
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
