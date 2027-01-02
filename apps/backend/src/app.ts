import {
  createHash,
  createPublicKey,
  randomBytes,
  randomInt,
  randomUUID,
  verify as verifySignature,
} from "node:crypto";
import Fastify, { type FastifyReply, type FastifyRequest } from "fastify";
import cookie from "@fastify/cookie";
import rateLimit from "@fastify/rate-limit";
import { hash } from "@node-rs/argon2";
import { z } from "zod";
import type { Pool } from "pg";
// Relative import compiles into the same deployment tree; no runtime TS loader.
import {
  accessMessage,
  accessRequest,
  enrollment,
  enrollmentCode,
  ENROLLMENT_CODE_ALPHABET,
  heartbeat,
  heartbeatMessage,
  helpersMessage,
  helpersRequest,
  IDLE_MINUTES,
  type PowerAction,
  WARNING_ACTIONS,
  SUPPORT_CODE_ALPHABET,
  supportMessage,
  supportRequest,
} from "../../../packages/protocol/src/index.js";
import type { Config } from "./config.js";
import { machinePolling } from "./machine-polling.js";
import { keepHealth } from "./health.js";
import { registerSessions } from "./sessions.js";
import { registerAccountData } from "./account-data.js";
import { claimTeamInvites, registerTeam, syncTeam } from "./team.js";
import { createPasswordPace, type PasswordPace } from "./password-pace.js";
import { registerSupportLinks } from "./support-links.js";
import { purgeStale } from "./retention.js";
import { noteChanges, registerTimeline } from "./timeline.js";
import {
  recordError,
  registerErrorReports,
  serverFailure,
} from "./error-reports.js";
import { registerDeviceLinks } from "./device-links.js";
import { registerTerminalFinish } from "./terminal-finish.js";
import { looksFor, registerNeighbourLook } from "./neighbour-look.js";
import { registerDeviceRemoval } from "./device-removal.js";
import { createRemovalSigner, registerRemovalKey } from "./removal-order.js";
import { registerSupportWorkflow } from "./support-workflow.js";
import { registerMfa } from "./mfa.js";
import { createFresh } from "./fresh.js";
import { countWrongPassword } from "./sign-in-warnings.js";
import { createMailer, type Mailer } from "./mail.js";
import { createTell, registerAccountNotices } from "./account-notices.js";
import { askedFrom } from "./asked-from.js";
import { registerSessionPeople } from "./session-people.js";
import { registerContact } from "./contact.js";
import { registerEventLog } from "./event-log.js";
import { createPush, readPushKey, registerPush, type Push } from "./push.js";
import {
  alertPhones,
  alertsWait,
  promptPhones,
  registerPhoneAlerts,
} from "./phone-alerts.js";
import { registerNotifications, reportAvailability } from "./notifications.js";
import { registerPersonAdministrator } from "./person-administrator.js";
import { registerPrompts } from "./prompts.js";
import { registerSignup } from "./signup.js";
import { registerSignInMethods } from "./sign-in-methods.js";
import { createGoogle, type Google } from "./google.js";
import { registerDrive } from "./drive.js";
import {
  leakedPassword,
  newPassword,
  passwordMatches,
  type LeakCheck,
} from "./passwords.js";
import { registerDevicePairing } from "./device-pairing.js";
import { registerBootAvailability } from "./boot-availability.js";
import { registerSigninAuthority } from "./signin-authority.js";
import { registerViewerBrowsers } from "./viewer-browsers.js";
import { goneSql, interactiveReadySql } from "./machine-readiness.js";

// A support code is typed by hand, so it is short-lived and single-use.
const SUPPORT_CODE_MINUTES = 15;
// Bounds on what one account can pile up, beyond the per-route rate limits.
const MAX_PENDING_ENROLLMENTS = 10;
const MAX_MACHINES = 50;
const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");
const login = z
  .object({ email: z.email().max(254), password: z.string().min(1).max(512) })
  .strict();

export async function createApp(
  pool: Pool,
  config: Config,
  options: {
    mailer?: Mailer | null;
    google?: Google | null;
    /** Google's side of saving to Drive, for a test. */
    drive?: typeof fetch;
    push?: Push;
    leaked?: LeakCheck;
    /** How wrong passwords for one address are slowed down, for a test. */
    passwordPace?: PasswordPace;
  } = {},
) {
  const passwordPace = options.passwordPace ?? createPasswordPace();
  const app = Fastify({
    bodyLimit: 4096,
    logger:
      config.NODE_ENV === "test"
        ? false
        : {
            redact: [
              "req.headers.authorization",
              "req.headers.cookie",
              'res.headers["set-cookie"]',
            ],
          },
    // Only the explicitly configured private proxy network may forward client IPs.
    trustProxy: config.TRUST_PROXY_CIDR ?? false,
  });
  await app.register(cookie);
  await app.register(rateLimit, { max: 120, timeWindow: "1 minute" });
  const mailer =
    options.mailer === undefined ? createMailer(config) : options.mailer;
  const google =
    options.google === undefined ? createGoogle(config) : options.google;
  // A test never asks the outside service.
  const leaked =
    options.leaked ??
    (config.NODE_ENV === "test" ? async () => false : leakedPassword);
  app.addHook("onSend", async (_request, reply) => {
    reply.header("Cache-Control", "no-store");
    reply.header("X-Content-Type-Options", "nosniff");
  });
  // Request bodies, keys, codes, password hashes and signatures never enter logs.
  app.setErrorHandler((error, request, reply) => {
    const status =
      error instanceof Error &&
      "statusCode" in error &&
      typeof error.statusCode === "number"
        ? error.statusCode
        : 500;
    if (status >= 500)
      void recordError(
        pool,
        serverFailure(
          error,
          `${request.method} ${request.routeOptions.url ?? "unknown"}`,
        ),
      ).catch(() => undefined);
    reply
      .code(status)
      .send({ error: status === 429 ? "Too many requests" : "Request failed" });
  });

  async function browserSession(
    request: FastifyRequest,
  ): Promise<{ account: string; guest: boolean } | null> {
    const token = request.cookies.remote_session;
    if (!token || !/^[A-Za-z0-9_-]{43}$/.test(token)) return null;
    const result = await pool.query<{ account_id: string; guest: boolean }>(
      `SELECT b.account_id,(a.guest_expires_at IS NOT NULL) AS guest
       FROM browser_sessions b JOIN accounts a ON a.id=b.account_id
       WHERE b.token_hash=$1 AND b.expires_at>now()`,
      [digest(token)],
    );
    const row = result.rows[0];
    return row ? { account: row.account_id, guest: row.guest } : null;
  }
  // The signed-in account. A guest (a helper who redeemed a support code without an account) is not one.
  async function owner(request: FastifyRequest): Promise<string | null> {
    const session = await browserSession(request);
    return session && !session.guest ? session.account : null;
  }
  // Accounts and guests alike: only support-session routes accept a guest.
  async function accountOrGuest(request: FastifyRequest) {
    return (await browserSession(request))?.account ?? null;
  }
  const GUEST_HOURS = 4;
  const guests = {
    hours: GUEST_HOURS,
    async create(client: { query: Pool["query"] }) {
      const id = randomUUID();
      const token = randomBytes(32).toString("base64url");
      await client.query(
        "INSERT INTO accounts(id,email,password_hash,guest_expires_at) VALUES ($1,$2,'!',now()+make_interval(hours=>$3))",
        [id, `guest-${id}@guest.invalid`, GUEST_HOURS],
      );
      await client.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+make_interval(hours=>$3))",
        [digest(token), id, GUEST_HOURS],
      );
      return { account: id, token };
    },
    setCookie(reply: FastifyReply, token: string) {
      reply.setCookie("remote_session", token, {
        httpOnly: true,
        secure: config.NODE_ENV === "production",
        sameSite: "strict",
        path: "/",
        maxAge: GUEST_HOURS * 3600,
      });
    },
  };
  // Expired guests, their sessions and history go away with their account.
  const purgeGuests = () =>
    void pool
      .query("DELETE FROM accounts WHERE guest_expires_at<now()")
      .then(() => purgeStale(pool))
      .catch(() => undefined);
  purgeGuests();
  const purgeTimer = setInterval(purgeGuests, 10 * 60 * 1000);
  purgeTimer.unref();
  app.addHook("onClose", async () => clearInterval(purgeTimer));
  registerErrorReports(app, pool, config.WEB_ORIGIN);
  function sameOrigin(request: FastifyRequest) {
    return request.headers.origin === config.WEB_ORIGIN;
  }
  // True only when the signature is by the enrolled, unrevoked computer's own key.
  async function signedByMachine(
    machineId: string,
    message: string,
    signature: string,
    // To say that it is gone: a device that is still listed, or one the owner asked to uninstall (already revoked).
    leaving: boolean | "receipt" = false,
  ): Promise<boolean> {
    const result = await pool.query<{ public_key: Buffer }>(
      leaving === "receipt"
        ? "SELECT public_key FROM machines WHERE id=$1 AND uninstall_requested_at IS NOT NULL AND revoked_at IS NOT NULL"
        : leaving
          ? `SELECT public_key FROM machines WHERE id=$1 AND uninstalled_at IS NULL
           AND (revoked_at IS NULL OR uninstall_requested_at IS NOT NULL)`
          : "SELECT public_key FROM machines WHERE id=$1 AND revoked_at IS NULL",
      [machineId],
    );
    const rawKey = result.rows[0]?.public_key;
    if (!rawKey) return false;
    const key = createPublicKey({
      key: Buffer.concat([
        Buffer.from("302a300506032b6570032100", "hex"),
        rawKey,
      ]),
      type: "spki",
      format: "der",
    });
    return verifySignature(
      null,
      Buffer.from(message),
      key,
      Buffer.from(signature, "base64"),
    );
  }
  async function startSession(accountId: string, request: FastifyRequest) {
    const token = randomBytes(32).toString("base64url");
    const from = askedFrom(request);
    await pool.query(
      "INSERT INTO browser_sessions(token_hash,account_id,expires_at,browser,time_zone) VALUES ($1,$2,now()+interval '8 hours',$3,$4)",
      [digest(token), accountId, from.browser, from.timeZone],
    );
    // Team places saved for this address become memberships now that it has signed in to a confirmed account.
    // A failure here must not stop the sign-in; the next sign-in tries again.
    try {
      const revoked = await claimTeamInvites(pool, accountId);
      if (revoked.length)
        await sessionRequests.endRelationshipSessions(revoked);
    } catch (error) {
      app.log.error({ error }, "Team places could not be claimed");
    }
    return token;
  }
  function setSessionCookie(reply: FastifyReply, token: string) {
    reply.setCookie("remote_session", token, {
      httpOnly: true,
      secure: config.NODE_ENV === "production",
      sameSite: "strict",
      path: "/",
      maxAge: 8 * 3600,
    });
  }
  const push =
    options.push ??
    (config.PUSH_KEY
      ? createPush(pool, readPushKey(config.PUSH_KEY), (reason) =>
          app.log.warn({ reason }, "A phone could not be woken"),
        )
      : null);
  const tell = createTell(
    pool,
    mailer,
    config.WEB_ORIGIN,
    (error) =>
      app.log.error(
        { reason: error instanceof Error ? error.message : "unknown" },
        "Could not tell an owner about a change",
      ),
    async (account) => push && alertPhones(pool, push, account),
  );
  registerPhoneAlerts(app, pool, owner, sameOrigin, signedByMachine);
  registerAccountNotices(app, pool, owner, sameOrigin);
  registerNotifications(app, pool, owner, sameOrigin);
  registerTimeline(app, pool, owner);
  // Not in the first minutes: after a long stop of this server every computer looks gone until it reports again.
  const started = Date.now();
  const availabilityTimer = setInterval(() => {
    if (Date.now() - started > 6 * 60 * 1000)
      void reportAvailability(pool, tell).catch(() => undefined);
    // Two minutes are enough here: whoever is there has reported again by then.
    if (Date.now() - started > 3 * 60 * 1000)
      void noteChanges(pool, null).catch(() => undefined);
    if (push) void alertPhones(pool, push).catch(() => undefined);
  }, 60 * 1000);
  availabilityTimer.unref();
  // A computer that fell silent, somebody who asks to connect, or its owner connecting says nothing by itself.
  const promptTimer = setInterval(() => {
    if (push) void promptPhones(pool, push).catch(() => undefined);
  }, 5 * 1000);
  promptTimer.unref();
  app.addHook("onClose", async () => {
    clearInterval(availabilityTimer);
    clearInterval(promptTimer);
  });
  registerEventLog(app, pool, owner, sameOrigin);
  registerContact(app, mailer, config.CONTACT_TO, sameOrigin);
  const signup = registerSignup(
    app,
    pool,
    config,
    mailer,
    sameOrigin,
    startSession,
    setSessionCookie,
    leaked,
    Boolean(google),
  );
  const fresh = createFresh(pool);
  const mfa = registerMfa(
    app,
    pool,
    config,
    owner,
    sameOrigin,
    startSession,
    setSessionCookie,
    tell,
    fresh,
  );
  registerSignInMethods(
    app,
    pool,
    config,
    mailer,
    google,
    signup,
    owner,
    sameOrigin,
    mfa,
    startSession,
    setSessionCookie,
    tell,
  );
  const drive = registerDrive(
    app,
    pool,
    config,
    owner,
    sameOrigin,
    options.drive,
  );
  registerAccountData(
    app,
    pool,
    owner,
    sameOrigin,
    mfa,
    (reply) => reply.clearCookie("remote_session", { path: "/" }),
    fresh,
    leaked,
    tell,
    drive.forget,
  );
  const sessionRequests = await registerSessions(
    app,
    pool,
    config,
    accountOrGuest,
    guests,
    tell,
    (machineId) => void push?.wake(machineId),
    fresh,
  );
  registerPersonAdministrator(
    app,
    pool,
    config.PERSON_ADMINISTRATOR_ENABLED === "true",
    owner,
    sameOrigin,
    fresh,
    tell,
  );
  registerPush(app, pool, signedByMachine);

  const signRemoval = createRemovalSigner(config);
  registerRemovalKey(app, config);
  registerBootAvailability(app, pool, signedByMachine, signRemoval);
  const signin = registerSigninAuthority(
    app,
    pool,
    config,
    owner,
    sessionRequests.stopSession,
    sessionRequests.tellDriver,
    signRemoval,
    tell,
  );
  registerViewerBrowsers(
    app,
    pool,
    owner,
    sameOrigin,
    signin.stopLeases,
    tell,
    config.PERSON_ADMINISTRATOR_ENABLED === "true",
  );
  registerPrompts(
    app,
    pool,
    signin.mediaEnabled,
    async (account) => push && promptPhones(pool, push, account),
    signedByMachine,
  );
  registerSessionPeople(app, pool, accountOrGuest, sameOrigin, {
    controlEnabled: sessionRequests.controlEnabled,
    tellDriver: (person, driving) =>
      person.lease
        ? signin.tellDriver(person.id, driving)
        : sessionRequests.tellDriver(person.id, driving),
    remove: (person) =>
      person.lease
        ? signin.stopLease(person.id)
        : sessionRequests.stopSession(person.id),
  });
  registerDevicePairing(app, pool, owner, sameOrigin);
  registerTeam(
    app,
    pool,
    owner,
    sameOrigin,
    sessionRequests.endRelationshipSessions,
    tell,
    fresh,
  );

  registerSupportLinks(
    app,
    pool,
    config,
    owner,
    sameOrigin,
    signedByMachine,
    sessionRequests.wake,
    sessionRequests.endMachineSessions,
  );

  registerSupportWorkflow(
    app,
    pool,
    owner,
    sameOrigin,
    signedByMachine,
    sessionRequests.wake,
    sessionRequests.endMachineSessions,
  );
  registerDeviceLinks(app, pool, config, signedByMachine, tell);
  registerTerminalFinish(app, pool, owner, sameOrigin, signedByMachine, tell);
  registerNeighbourLook(
    app,
    pool,
    owner,
    sameOrigin,
    signedByMachine,
    sessionRequests.wake,
  );
  registerDeviceRemoval(
    app,
    pool,
    owner,
    sameOrigin,
    signedByMachine,
    sessionRequests.wake,
    sessionRequests.endMachineSessions,
    sessionRequests.endRelationshipSessions,
    syncTeam,
    tell,
    push,
  );

  app.get("/health", async () => ({ status: "ok", service: "beacon-remote" }));
  app.get("/ready", async () => {
    await pool.query("SELECT 1 FROM machines LIMIT 1");
    return { status: "ok" };
  });

  app.post(
    "/api/account/setup",
    { config: { rateLimit: { max: 5, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const parsed = login
        .extend({
          token: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
          password: newPassword,
        })
        .safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid account setup" });
      if (await leaked(parsed.data.password))
        return reply
          .code(422)
          .send({ error: "That password is in a data leak" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const invitation = await client.query(
          "UPDATE account_invitations SET claimed_at=now() WHERE token_hash=$1 AND claimed_at IS NULL AND expires_at>now() RETURNING token_hash",
          [digest(parsed.data.token)],
        );
        if (invitation.rowCount !== 1) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Invitation unavailable" });
        }
        await client.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
          [
            randomUUID(),
            parsed.data.email.toLowerCase(),
            await hash(parsed.data.password),
          ],
        );
        await client.query("COMMIT");
        return { ok: true };
      } catch (failure) {
        await client.query("ROLLBACK");
        if (
          failure &&
          typeof failure === "object" &&
          "code" in failure &&
          failure.code === "23505"
        )
          return reply.code(400).send({ error: "Account setup unavailable" });
        throw failure;
      } finally {
        client.release();
      }
    },
  );

  // Operator-issued one-time link: sets a new password, signs out every browser, and leaves
  // two-step sign-in in place (an operator removes that separately when the authenticator is lost).
  app.post(
    "/api/account/recover",
    { config: { rateLimit: { max: 5, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const parsed = z
        .object({
          token: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
          password: newPassword,
        })
        .strict()
        .safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid recovery" });
      if (await leaked(parsed.data.password))
        return reply
          .code(422)
          .send({ error: "That password is in a data leak" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const claimed = await client.query<{ account_id: string }>(
          "UPDATE account_recoveries SET claimed_at=now() WHERE token_hash=$1 AND claimed_at IS NULL AND expires_at>now() RETURNING account_id",
          [digest(parsed.data.token)],
        );
        if (!claimed.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Recovery link unavailable" });
        }
        const accountId = claimed.rows[0]!.account_id;
        await client.query("UPDATE accounts SET password_hash=$2 WHERE id=$1", [
          accountId,
          await hash(parsed.data.password),
        ]);
        await client.query("DELETE FROM browser_sessions WHERE account_id=$1", [
          accountId,
        ]);
        // Any other recovery link for this account stops working: an older or leaked one must not undo this reset.
        await client.query(
          "UPDATE account_recoveries SET claimed_at=now() WHERE account_id=$1 AND claimed_at IS NULL",
          [accountId],
        );
        await client.query("COMMIT");
        void tell(accountId, "password-changed", [], request);
        return { ok: true };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );

  app.post(
    "/api/login",
    { config: { rateLimit: { max: 8, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const parsed = login.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid login" });
      // Repeated wrong passwords for one address wait longer each time, one try at a time, but never lock it.
      const done = await passwordPace.turn(parsed.data.email);
      if (!done)
        return reply.code(429).send({
          error:
            "Another sign-in for this address is still being checked. Wait a moment and try again.",
        });
      let valid = false;
      let account:
        | { id: string; password_hash: string; email_verified: boolean }
        | undefined;
      try {
        const result = await pool.query<{
          id: string;
          password_hash: string;
          email_verified: boolean;
        }>(
          "SELECT id,password_hash,email_verified FROM accounts WHERE email=$1 AND guest_expires_at IS NULL",
          [parsed.data.email.toLowerCase()],
        );
        account = result.rows[0];
        valid = await passwordMatches(
          account?.password_hash,
          parsed.data.password,
        );
      } finally {
        done(valid && Boolean(account));
      }
      if (!valid || !account) {
        // Not waited for: a slower answer would tell that the account exists.
        if (account)
          void countWrongPassword(pool, account.id).catch((error: unknown) =>
            request.log.error({ err: error }, "Could not count a failed login"),
          );
        return reply.code(401).send({ error: "Invalid login" });
      }
      // Only after the right password is it said that the address still needs confirming.
      if (!account.email_verified)
        return reply
          .code(403)
          .send({ error: "Confirm your email first", unverified: true });
      // With two-step sign-in on, the password alone starts nothing: the browser gets a short-lived
      // challenge and must present a code before any session exists.
      if (mfa.available && (await mfa.enabled(account.id)))
        return {
          mfaRequired: true,
          challenge: await mfa.challengeFor(account.id),
        };
      setSessionCookie(reply, await startSession(account.id, request));
      return { ok: true };
    },
  );

  app.post("/api/logout", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    if (request.cookies.remote_session)
      await pool.query("DELETE FROM browser_sessions WHERE token_hash=$1", [
        digest(request.cookies.remote_session),
      ]);
    reply.clearCookie("remote_session", { path: "/" });
    return { ok: true };
  });

  // Not signed in is an ordinary answer here, so the sign-in page causes no failed requests.
  app.get("/api/signed-in", async (request) => ({
    signedIn: Boolean(await owner(request)),
  }));

  app.get("/api/machines", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const result = await pool.query(
      `SELECT m.id,m.name,m.phone,m.linux,m.group_name AS "group",m.tags,m.note,m.favourite,m.last_seen_at AS "lastSeenAt",m.revoked_at AS "revokedAt",m.host_instance_id AS "hostInstanceId",
       m.host_console_session_id::double precision AS "hostConsoleSessionId",
       translate(encode(m.public_key,'base64'),'+/=','-_') AS "identityKey",
       ${interactiveReadySql} AS online,
       COALESCE(a.mode,'attended') AS "accessMode",COALESCE(a.allow_control,false) AS "allowControl",COALESCE(a.helpers_unattended,'off') AS "helpersUnattended",m.displays,m.idle_minutes AS "idleMinutes",m.idle_end AS "canEndIdle",m.home_only AS "homeOnly",(m.support_link_id IS NOT NULL) AS temporary,
       m.terminal_finish AS "terminalFinish",m.terminal_finish_ready AS "canTerminalFinish",
       m.stay_reachable AS "stayReachable",m.stay_reachable_ready AS "canStayReachable",
       CASE WHEN m.revoked_at IS NULL AND m.terminal_linger_seen_at>now()-interval '45 seconds' AND m.terminal_linger_until>now()
         THEN floor(extract(epoch FROM m.terminal_linger_until)*1000)::double precision END AS "terminalFinishingUntil",
       m.health,m.low_drives AS "lowDrives",(m.revoked_at IS NULL AND n.found) AS wakeable,
       (m.revoked_at IS NULL AND NOT m.phone AND COALESCE(cardinality(m.macs),0)>0
         AND NOT COALESCE(m.last_seen_at>now()-interval '45 seconds',false)
         AND EXISTS (SELECT 1 FROM machines v WHERE v.account_id=m.account_id AND v.id<>m.id AND v.revoked_at IS NULL
           AND v.support_link_id IS NULL AND v.looks_ready AND v.lan_key=m.lan_key AND v.public_ip_hash=m.public_ip_hash
           AND v.last_seen_at>now()-interval '45 seconds')) AS "canLook",
       (m.revoked_at IS NULL AND (${goneSql} OR NOT COALESCE(m.last_seen_at>now()-interval '45 seconds',false)) AND n.found
         OR ($2 AND m.revoked_at IS NULL AND NOT COALESCE(m.last_seen_at>now()-interval '45 seconds',false)
           AND EXISTS (SELECT 1 FROM push_registrations p WHERE p.machine_id=m.id))) AS "canWake",
       (m.uninstall_requested_at IS NOT NULL AND m.uninstalled_at IS NULL) AS "uninstallPending",
       m.uninstalled_at AS "uninstalledAt", CASE WHEN m.removal_stage='finalizing' AND m.removal_deadline<=now()
         THEN 'unknown' ELSE m.removal_stage END AS "removalStage",
       CASE WHEN m.revoked_at IS NULL AND (${goneSql} OR b.last_seen_at>now()-interval '45 seconds' AND b.state NOT IN ('asleep','off'))
         THEN b.state ELSE NULL END AS "bootState"
       FROM machines m LEFT JOIN machine_access a ON a.machine_id=m.id
       LEFT JOIN boot_agents b ON b.machine_id=m.id
       CROSS JOIN LATERAL (SELECT COALESCE(cardinality(m.macs),0)>0
         AND EXISTS (SELECT 1 FROM machines v WHERE v.account_id=m.account_id AND v.id<>m.id AND v.revoked_at IS NULL
           AND v.support_link_id IS NULL AND v.lan_key=m.lan_key AND v.public_ip_hash=m.public_ip_hash
           AND v.last_seen_at>now()-interval '45 seconds') AS found) n
       WHERE m.account_id=$1 AND (m.revoked_at IS NULL OR m.cleared_at IS NULL OR m.cleared_at<m.revoked_at) ORDER BY m.created_at`,
      [account, push !== null],
    );
    return { machines: result.rows };
  });

  app.get("/api/account/sessions", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const result = await pool.query(
      `SELECT left(token_hash,16) AS id, expires_at AS "expiresAt", browser, authenticated_at AS "signedInAt", token_hash=$2 AS current
       FROM browser_sessions WHERE account_id=$1 AND expires_at>now()
       ORDER BY expires_at DESC LIMIT 100`,
      [account, digest(request.cookies.remote_session!)],
    );
    return { sessions: result.rows };
  });

  app.post("/api/machines/:id/favourite", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    const body = z
      .object({ favourite: z.boolean() })
      .strict()
      .safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid favourite" });
    const result = await pool.query(
      "UPDATE machines SET favourite=$3 WHERE id=$1 AND account_id=$2",
      [path.data.id, account, body.data.favourite],
    );
    if (result.rowCount !== 1)
      return reply.code(404).send({ error: "Computer unavailable" });
    return { ok: true };
  });

  app.post("/api/machines/:id/name", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    const body = z
      .object({
        name: z.string().trim().min(1).max(80),
        // Omitted leaves the group alone; null or an empty string clears it.
        group: z.string().trim().max(40).nullable().optional(),
        // The owner's own labels and notes; left out, they stay as they are.
        tags: z
          .array(
            z
              .string()
              .trim()
              .min(1)
              .max(30)
              .refine((tag) => !tag.includes(",")),
          )
          .max(10)
          .refine(
            (tags) =>
              new Set(tags.map((tag) => tag.toLowerCase())).size ===
              tags.length,
          )
          .optional(),
        note: z.string().trim().max(1000).nullable().optional(),
      })
      .strict()
      .safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid computer name" });
    const setGroup = body.data.group !== undefined;
    const result = await pool.query(
      `WITH renamed AS (UPDATE machines SET name=$3,group_name=CASE WHEN $4 THEN NULLIF($5,'') ELSE group_name END,
         tags=COALESCE($6::text[],tags),note=CASE WHEN $7 THEN NULLIF($8,'') ELSE note END
         WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL RETURNING id)
       INSERT INTO audit_events(account_id,machine_id,action) SELECT $2,id,'machine.renamed' FROM renamed RETURNING machine_id`,
      [
        path.data.id,
        account,
        body.data.name,
        setGroup,
        body.data.group ?? null,
        body.data.tags ?? null,
        body.data.note !== undefined,
        body.data.note ?? null,
      ],
    );
    if (result.rowCount !== 1)
      return reply.code(404).send({ error: "Computer unavailable" });
    // A group change can move the computer in or out of a team's scope.
    if (setGroup)
      await sessionRequests.endRelationshipSessions(
        await syncTeam(pool, account),
      );
    return { ok: true };
  });

  app.post("/api/account/sessions/end-others", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    await pool.query(
      "DELETE FROM browser_sessions WHERE account_id=$1 AND token_hash<>$2",
      [account, digest(request.cookies.remote_session!)],
    );
    return { ok: true };
  });

  // One browser. The id is the start of a hash, so it signs nobody in.
  app.post("/api/account/sessions/end", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const parsed = z
      .object({ id: z.string().regex(/^[0-9a-f]{16}$/) })
      .strict()
      .safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid browser" });
    const ended = await pool.query(
      "DELETE FROM browser_sessions WHERE account_id=$1 AND left(token_hash,16)=$2 AND token_hash<>$3",
      [account, parsed.data.id, digest(request.cookies.remote_session!)],
    );
    if (!ended.rowCount)
      return reply.code(404).send({ error: "Browser unavailable" });
    return { ok: true };
  });

  app.get("/api/activity", async (request, reply) => {
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const query = z
      .object({
        machineId: z.uuid().optional(),
        // Only warnings, looked for in the whole history: ordinary activity must not push them out of the list.
        warnings: z.literal("1").optional(),
      })
      .strict()
      .safeParse(request.query);
    if (!query.success)
      return reply.code(400).send({ error: "Invalid activity filter" });
    const result = await pool.query(
      `SELECT a.id::text, a.action, a.occurred_at AS "occurredAt", m.name AS "machineName",
              CASE WHEN ac.guest_expires_at IS NOT NULL THEN 'Guest helper (no account)' ELSE ac.email END AS "actor"
       FROM audit_events a LEFT JOIN machines m ON m.id=a.machine_id AND m.account_id=a.account_id
       LEFT JOIN accounts ac ON ac.id=a.actor_account_id
       WHERE a.account_id=$1 AND ($2::uuid IS NULL OR a.machine_id=$2)
         AND ($3::text[] IS NULL OR a.action=ANY($3))
       ORDER BY a.occurred_at DESC,a.id DESC LIMIT 100`,
      [
        account,
        query.data.machineId ?? null,
        query.data.warnings ? WARNING_ACTIONS : null,
      ],
    );
    return { events: result.rows };
  });

  app.post(
    "/api/enrollments",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const account = await owner(request);
      if (!account) return reply.code(401).send({ error: "Sign in required" });
      const pending = await pool.query(
        "SELECT count(*)::int AS n FROM enrollments WHERE account_id=$1 AND claimed_at IS NULL AND cancelled_at IS NULL AND expires_at>now()",
        [account],
      );
      if (pending.rows[0].n >= MAX_PENDING_ENROLLMENTS)
        return reply.code(429).send({ error: "Too many pending codes" });
      const symbols = Array.from(
        { length: 8 },
        () =>
          ENROLLMENT_CODE_ALPHABET[randomInt(ENROLLMENT_CODE_ALPHABET.length)],
      ).join("");
      const code = `${symbols.slice(0, 4)}-${symbols.slice(4)}`;
      await pool.query(
        "INSERT INTO enrollments(code_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '15 minutes')",
        [digest(code), account],
      );
      reply.header("Cache-Control", "no-store");
      return { code, expiresInSeconds: 900, version: 1 };
    },
  );

  for (const action of ["status", "cancel"] as const) {
    app.post(
      `/api/enrollments/${action}`,
      { config: { rateLimit: { max: 90, timeWindow: "1 minute" } } },
      async (request, reply) => {
        reply.header("Cache-Control", "no-store");
        if (!sameOrigin(request))
          return reply.code(403).send({ error: "Origin rejected" });
        const account = await owner(request);
        if (!account)
          return reply.code(401).send({ error: "Sign in required" });
        const parsed = z
          .object({ code: enrollmentCode })
          .strict()
          .safeParse(request.body);
        if (!parsed.success)
          return reply.code(400).send({ error: "Invalid enrollment" });
        const values = [digest(parsed.data.code), account];
        if (action === "cancel") {
          // Serializes with claim: cancellation never revokes a machine whose
          // enrollment already won, and a winning cancellation cannot be claimed.
          await pool.query(
            `UPDATE enrollments SET
           cancelled_at=CASE WHEN claimed_at IS NULL THEN COALESCE(cancelled_at,now()) ELSE cancelled_at END,
           expires_at=CASE WHEN claimed_at IS NULL THEN LEAST(expires_at,now()) ELSE expires_at END
           WHERE code_hash=$1 AND account_id=$2`,
            values,
          );
        }
        const result = await pool.query(
          `SELECT e.claimed_at,e.cancelled_at,e.expires_at,e.expires_at<=now() AS expired,m.id,m.name FROM enrollments e
        LEFT JOIN machines m ON m.id=e.machine_id AND m.account_id=e.account_id
        WHERE e.code_hash=$1 AND e.account_id=$2`,
          values,
        );
        const row = result.rows[0];
        if (!row)
          return reply.code(404).send({ error: "Enrollment unavailable" });
        return {
          state: row.claimed_at
            ? "claimed"
            : row.cancelled_at
              ? "cancelled"
              : row.expired
                ? "expired"
                : "waiting",
          expiresAt: new Date(row.expires_at).toISOString(),
          machine:
            row.claimed_at && row.id ? { id: row.id, name: row.name } : null,
        };
      },
    );
  }

  app.post(
    "/api/agent/enroll",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = enrollment.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid enrollment" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const result = await client.query<{ account_id: string }>(
          `UPDATE enrollments SET claimed_at=now()
         WHERE code_hash=$1 AND claimed_at IS NULL AND cancelled_at IS NULL AND expires_at>now() RETURNING account_id`,
          [digest(parsed.data.code)],
        );
        const account = result.rows[0]?.account_id;
        if (!account) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Enrollment unavailable" });
        }
        const owned = await client.query(
          "SELECT count(*)::int AS n FROM machines WHERE account_id=$1 AND revoked_at IS NULL AND support_link_id IS NULL",
          [account],
        );
        if (owned.rows[0].n >= MAX_MACHINES) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Enrollment unavailable" });
        }
        const id = randomUUID();
        await client.query(
          "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,$3,$4)",
          [
            id,
            account,
            parsed.data.name,
            Buffer.from(parsed.data.publicKey, "base64"),
          ],
        );
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
          [account, id, "machine.enrolled"],
        );
        await client.query(
          "UPDATE enrollments SET machine_id=$2 WHERE code_hash=$1",
          [digest(parsed.data.code), id],
        );
        // A new computer joins the teams whose scope covers it.
        await syncTeam(client, account);
        await client.query("COMMIT");
        void tell(account, "computer-added", [parsed.data.name]);
        return { version: 1, machineId: id, heartbeatIntervalSeconds: 15 };
      } catch {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Enrollment unavailable" });
      } finally {
        client.release();
      }
    },
  );

  app.post("/api/agent/heartbeat", machinePolling, async (request, reply) => {
    const query = z
      .object({ wait: z.literal("1").optional(), handled: z.uuid().optional() })
      .strict()
      .safeParse(request.query);
    // `handled` only hides a grant the host already dealt with, so it is fine without a long poll. Older
    // hosts send it alone after one failed request and must be able to recover.
    if (!query.success)
      return reply.code(400).send({ error: "Invalid heartbeat options" });
    const parsed = heartbeat.safeParse(request.body);
    if (!parsed.success)
      return reply.code(400).send({ error: "Invalid heartbeat" });
    const body = parsed.data;
    if (Math.abs(Date.now() - body.timestamp) > 30_000)
      return reply.code(401).send({ error: "Heartbeat rejected" });
    if (
      !(await signedByMachine(
        body.machineId,
        heartbeatMessage(
          body.machineId,
          body.timestamp,
          body.nonce,
          body.instanceId,
          body.consoleSessionId,
        ),
        body.signature,
      ))
    ) {
      // A revoked computer the owner asked to uninstall gets only that instruction, signed for by its own key.
      if (
        await signedByMachine(
          body.machineId,
          heartbeatMessage(
            body.machineId,
            body.timestamp,
            body.nonce,
            body.instanceId,
            body.consoleSessionId,
          ),
          body.signature,
          true,
        )
      ) {
        const asked = (
          await pool.query<{ public_key: Buffer; at: Date }>(
            "SELECT public_key,uninstall_requested_at AS at FROM machines WHERE id=$1",
            [body.machineId],
          )
        ).rows[0]!;
        return {
          ok: true,
          version: 1,
          // Programs from before ADR 0081 look only at this; later ones obey nothing but the signed order.
          uninstall: true,
          removal: signRemoval({
            component: "host",
            machineId: body.machineId,
            componentKey: asked.public_key,
            requestNonce: body.nonce,
            requestedAt: asked.at,
          }),
          access: {
            mode: "attended",
            allowControl: false,
            helpers: "off",
            version: 0,
          },
          pollAfterMillis: 15000,
          sessions: [],
        };
      }
      return reply.code(401).send({ error: "Heartbeat rejected" });
    }
    // Row lock serializes heartbeat and revocation. A replay cannot refresh presence.
    const client = await pool.connect();
    let restarted: boolean;
    let returned: boolean;
    let full: Awaited<ReturnType<typeof keepHealth>> = null;
    try {
      await client.query("BEGIN");
      const active = await client.query<{
        host_instance_id: string | null;
        away: boolean;
      }>(
        // Presence does not change a referenced key. NO KEY UPDATE still
        // serializes admission/revocation, while allowing a concurrent consent
        // transaction's audit FK check to finish before we invalidate its row.
        "SELECT host_instance_id,COALESCE(last_seen_at<now()-interval '45 seconds',true) AS away FROM machines WHERE id=$1 AND revoked_at IS NULL AND (temporary_until IS NULL OR temporary_until>now()) FOR NO KEY UPDATE",
        [body.machineId],
      );
      restarted =
        body.instanceId !== undefined &&
        active.rows[0]?.host_instance_id !== body.instanceId;
      returned = active.rows[0]?.away === true;
      if (!active.rowCount) {
        await client.query("ROLLBACK");
        return reply.code(401).send({ error: "Heartbeat rejected" });
      }
      const nonce = await client.query(
        "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
        [body.machineId, body.nonce],
      );
      if (!nonce.rowCount) {
        await client.query("ROLLBACK");
        return reply.code(409).send({ error: "Heartbeat rejected" });
      }
      await client.query(
        `UPDATE machines SET last_seen_at=now(),displays=COALESCE($2::jsonb,displays),
           macs=COALESCE($3::text[],macs),lan_key=COALESCE($4,lan_key),public_ip_hash=COALESCE($5,public_ip_hash),host_instance_id=$6,host_console_session_id=$7,viewer_limit=$8,person_tools=$9,idle_end=$10,phone=$11,home_only=$12,linux=$13,
           terminal_finish_ready=$14,stay_reachable_ready=$15,looks_ready=$16
         WHERE id=$1`,
        [
          body.machineId,
          body.displays ? JSON.stringify(body.displays) : null,
          body.network?.macs ?? null,
          body.network?.lan ?? null,
          body.network ? digest(request.ip) : null,
          body.instanceId ?? null,
          body.consoleSessionId ?? null,
          body.viewers ?? 1,
          body.personTools === true,
          body.idleEnd === true,
          body.phone === true,
          body.homeOnly === true,
          body.linux === true,
          body.terminalFinish === true,
          body.stayReachable === true,
          body.looks === true,
        ],
      );
      if (body.health)
        full = await keepHealth(client, body.machineId, body.health);
      // A host/context change permanently ends pinned grants. Returning to a
      // previous console or downgrading/upgrading heartbeat domains cannot
      // revive one that was never observed by the signaling timer in between.
      await client.query(
        `WITH ended AS (
          UPDATE view_sessions SET status='ended'
          WHERE machine_id=$1 AND host_instance_id IS NOT NULL
            AND status IN ('requested','connecting','active')
            AND (host_instance_id IS DISTINCT FROM $2::uuid OR host_console_session_id IS DISTINCT FROM $3::bigint)
          RETURNING account_id,machine_id,capability
        ) INSERT INTO audit_events(account_id,machine_id,action)
          SELECT account_id,machine_id,CASE WHEN capability='desktop:control'
            THEN 'desktop.control.interrupted:host-context-changed'
            ELSE 'desktop.view.interrupted:host-context-changed' END FROM ended`,
        [
          body.machineId,
          body.instanceId ?? null,
          body.consoleSessionId ?? null,
        ],
      );
      // Keep nonces longer than the signed timestamp acceptance window.
      await client.query(
        "DELETE FROM heartbeat_nonces WHERE machine_id=$1 AND received_at<now()-interval '2 minutes'",
        [body.machineId],
      );
      await client.query("COMMIT");
    } catch (error) {
      await client.query("ROLLBACK");
      throw error;
    } finally {
      client.release();
    }
    if (full) void tell(full.account, "drive-low", full.detail);
    if (returned) void noteChanges(pool, body.machineId).catch(() => undefined);
    // Before asking what waits for this computer, so its new run is offered the session at once.
    if (restarted) await sessionRequests.hostRestarted(body.machineId);
    const aborted = new AbortController();
    const disconnect = () => aborted.abort();
    reply.raw.once("close", disconnect);
    try {
      const wait = query.data.wait === "1" && sessionRequests.enabled;
      // Wait for a request first, then read the policy, so the answer is current: a long wait must
      // not hand the computer a policy from before it changed its own setting.
      const sessions = await sessionRequests.pending(body.machineId, {
        wait,
        handled: query.data.handled,
        signal: aborted.signal,
      });
      const policy = await pool.query<{
        mode: string;
        allow_control: boolean;
        version: number;
        helpers_unattended: string;
      }>(
        "SELECT mode,allow_control,version,helpers_unattended FROM machine_access WHERE machine_id=$1",
        [body.machineId],
      );
      // Wake-on-LAN requests this computer was asked to send for a neighbour (ADR 0042), each delivered once.
      const wake = await pool.query<{ id: string; mac: string }>(
        `UPDATE wake_requests SET delivered_at=now()
         WHERE via_machine_id=$1 AND delivered_at IS NULL AND created_at>now()-interval '2 minutes'
         RETURNING id,mac`,
        [body.machineId],
      );
      // A restart the owner asked for (ADR 0043), or to lock, sleep or sign out (ADR 0102), delivered once and only while
      // it is fresh.
      const asked = await pool.query<{
        id: string;
        action: "restart" | PowerAction;
        byHelper: boolean;
      }>(
        `UPDATE machine_restarts SET delivered_at=now()
         WHERE machine_id=$1 AND delivered_at IS NULL AND created_at>now()-interval '2 minutes'
         RETURNING id,action,by_helper AS "byHelper"`,
        [body.machineId],
      );
      const { id, action, byHelper } = asked.rows[0] ?? {};
      // Only for a computer that said it can (ADR 0127); it holds the computer awake while plugged in.
      const reachable =
        body.stayReachable === true
          ? {
              stayReachable:
                (
                  await pool.query<{ stay_reachable: boolean }>(
                    "SELECT stay_reachable FROM machines WHERE id=$1",
                    [body.machineId],
                  )
                ).rows[0]?.stay_reachable === true,
            }
          : {};
      return {
        ok: true,
        version: 1,
        wake: wake.rows,
        look: await looksFor(pool, body.machineId, body.looks === true),
        restart: action === "restart" ? { id, byHelper } : null,
        power: action && action !== "restart" ? { id, action } : null,
        // The computer follows a lowering done from the web; it never raises itself from this.
        access: {
          mode: policy.rows[0]?.mode ?? "attended",
          allowControl: policy.rows[0]?.allow_control ?? false,
          helpers: policy.rows[0]?.helpers_unattended ?? "off",
          version: policy.rows[0]?.version ?? 0,
        },
        alerts: body.phone === true && (await alertsWait(pool, body.machineId)),
        ...reachable,
        pollAfterMillis: wait ? 0 : 15000,
        sessions,
      };
    } finally {
      reply.raw.removeListener("close", disconnect);
    }
  });

  // The computer raises or lowers its own policy, signed with its identity key. This is the only
  // way a computer becomes reachable without a local Allow (ADR 0021).
  app.post(
    "/api/agent/access",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = accessRequest.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid access request" });
      const body = parsed.data;
      if (Math.abs(Date.now() - body.timestamp) > 30_000)
        return reply.code(401).send({ error: "Access request rejected" });
      if (
        !(await signedByMachine(
          body.machineId,
          accessMessage(
            body.machineId,
            body.timestamp,
            body.nonce,
            body.mode,
            body.allowControl,
          ),
          body.signature,
        ))
      )
        return reply.code(401).send({ error: "Access request rejected" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const machine = await client.query<{ account_id: string }>(
          "SELECT account_id FROM machines WHERE id=$1 AND revoked_at IS NULL AND support_link_id IS NULL FOR UPDATE",
          [body.machineId],
        );
        if (!machine.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(401).send({ error: "Access request rejected" });
        }
        const nonce = await client.query(
          "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
          [body.machineId, body.nonce],
        );
        if (!nonce.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(409).send({ error: "Access request rejected" });
        }
        const saved = await client.query<{ version: number }>(
          `INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,$2,$3)
           ON CONFLICT (machine_id) DO UPDATE SET mode=$2,allow_control=$3,updated_at=now(),
             version=CASE WHEN machine_access.mode=$2 AND machine_access.allow_control=$3
               THEN machine_access.version ELSE machine_access.version+1 END
           RETURNING version`,
          [body.machineId, body.mode, body.allowControl],
        );
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
          [
            machine.rows[0]!.account_id,
            body.machineId,
            body.mode === "trusted"
              ? body.allowControl
                ? "machine.access.trusted-control"
                : "machine.access.trusted-view"
              : "machine.access.attended",
          ],
        );
        await client.query("COMMIT");
        return {
          ok: true,
          access: {
            mode: body.mode,
            allowControl: body.allowControl,
            version: saved.rows[0]!.version,
          },
        };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );

  // The person at the computer asks for a one-time support code, signed with its identity key.
  // The code is shown only on that computer; it expires, works once and replaces any earlier one.
  app.post(
    "/api/agent/support",
    { config: { rateLimit: { max: 5, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = supportRequest.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid support request" });
      const body = parsed.data;
      if (Math.abs(Date.now() - body.timestamp) > 30_000)
        return reply.code(401).send({ error: "Support request rejected" });
      if (
        !(await signedByMachine(
          body.machineId,
          supportMessage(
            body.machineId,
            body.timestamp,
            body.nonce,
            body.capability,
          ),
          body.signature,
        ))
      )
        return reply.code(401).send({ error: "Support request rejected" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const machine = await client.query<{ account_id: string }>(
          "SELECT account_id FROM machines WHERE id=$1 AND revoked_at IS NULL FOR UPDATE",
          [body.machineId],
        );
        if (!machine.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(401).send({ error: "Support request rejected" });
        }
        const nonce = await client.query(
          "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
          [body.machineId, body.nonce],
        );
        if (!nonce.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(409).send({ error: "Support request rejected" });
        }
        if (body.capability === "desktop:control" && !config.CONTROL_ENABLED) {
          await client.query("ROLLBACK");
          return reply.code(403).send({ error: "Control unavailable" });
        }
        await client.query(
          "DELETE FROM support_invitations WHERE machine_id=$1 AND claimed_at IS NULL",
          [body.machineId],
        );
        const code = Array.from(
          { length: 8 },
          () => SUPPORT_CODE_ALPHABET[randomInt(SUPPORT_CODE_ALPHABET.length)],
        ).join("");
        const expiresAt = new Date(Date.now() + SUPPORT_CODE_MINUTES * 60_000);
        await client.query(
          "INSERT INTO support_invitations(code_hash,machine_id,capability,expires_at) VALUES ($1,$2,$3,$4)",
          [digest(code), body.machineId, body.capability, expiresAt],
        );
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
          [
            machine.rows[0]!.account_id,
            body.machineId,
            `support.invitation.created:${body.capability === "desktop:control" ? "control" : "view"}`,
          ],
        );
        await client.query("COMMIT");
        return {
          ok: true,
          code: `${code.slice(0, 4)}-${code.slice(4)}`,
          capability: body.capability,
          expiresAtMillis: expiresAt.getTime(),
        };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );

  // The computer decides whether people the owner remembered may connect without the local Allow.
  // Like trusted access, it is raised only here, signed with the computer's key (ADR 0027).
  app.post(
    "/api/agent/helpers",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (request, reply) => {
      const parsed = helpersRequest.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid helpers request" });
      const body = parsed.data;
      if (Math.abs(Date.now() - body.timestamp) > 30_000)
        return reply.code(401).send({ error: "Helpers request rejected" });
      if (
        !(await signedByMachine(
          body.machineId,
          helpersMessage(
            body.machineId,
            body.timestamp,
            body.nonce,
            body.level,
          ),
          body.signature,
        ))
      )
        return reply.code(401).send({ error: "Helpers request rejected" });
      if (body.level === "control" && config.CONTROL_ENABLED !== "true")
        return reply.code(403).send({ error: "Control unavailable" });
      const client = await pool.connect();
      try {
        await client.query("BEGIN");
        const machine = await client.query<{ account_id: string }>(
          "SELECT account_id FROM machines WHERE id=$1 AND revoked_at IS NULL AND support_link_id IS NULL FOR UPDATE",
          [body.machineId],
        );
        if (!machine.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(401).send({ error: "Helpers request rejected" });
        }
        const nonce = await client.query(
          "INSERT INTO heartbeat_nonces(machine_id,nonce) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING nonce",
          [body.machineId, body.nonce],
        );
        if (!nonce.rowCount) {
          await client.query("ROLLBACK");
          return reply.code(409).send({ error: "Helpers request rejected" });
        }
        const saved = await client.query<{ version: number }>(
          `INSERT INTO machine_access(machine_id,helpers_unattended) VALUES ($1,$2)
           ON CONFLICT (machine_id) DO UPDATE SET helpers_unattended=$2,updated_at=now(),
             version=CASE WHEN machine_access.helpers_unattended=$2
               THEN machine_access.version ELSE machine_access.version+1 END
           RETURNING version`,
          [body.machineId, body.level],
        );
        await client.query(
          "INSERT INTO audit_events(account_id,machine_id,action) VALUES ($1,$2,$3)",
          [
            machine.rows[0]!.account_id,
            body.machineId,
            `machine.helpers.${body.level}`,
          ],
        );
        await client.query("COMMIT");
        return { ok: true, level: body.level, version: saved.rows[0]!.version };
      } catch (error) {
        await client.query("ROLLBACK");
        throw error;
      } finally {
        client.release();
      }
    },
  );

  // The signed-in owner can always lower a computer's access. Raising it needs the computer.
  app.post("/api/machines/:id/access", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    const body = z
      .union([
        z.object({ mode: z.literal("attended") }).strict(),
        z.object({ allowControl: z.literal(false) }).strict(),
        z.object({ helpers: z.enum(["off", "view"]) }).strict(),
      ])
      .safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid access change" });
    if ("helpers" in body.data) {
      // Lowering how much remembered helpers may do without asking; a session that relied on the
      // old level ends with the version bump.
      const to = body.data.helpers;
      const lowered = await pool.query(
        `WITH lowered AS (
           UPDATE machine_access a SET helpers_unattended=$3,updated_at=now(),version=a.version+1
           FROM machines m WHERE a.machine_id=m.id AND m.id=$1 AND m.account_id=$2 AND m.revoked_at IS NULL
             AND ((a.helpers_unattended='control') OR (a.helpers_unattended='view' AND $3='off'))
           RETURNING m.id)
         INSERT INTO audit_events(account_id,machine_id,action)
         SELECT $2,id,'machine.helpers.'||$3 FROM lowered RETURNING machine_id`,
        [path.data.id, account, to],
      );
      return { ok: true, changed: (lowered.rowCount ?? 0) > 0 };
    }
    const attended = "mode" in body.data;
    const result = await pool.query(
      `WITH lowered AS (
         UPDATE machine_access a SET
           mode=CASE WHEN $3 THEN 'attended' ELSE a.mode END,
           allow_control=false,updated_at=now(),version=a.version+1
         FROM machines m WHERE a.machine_id=m.id AND m.id=$1 AND m.account_id=$2 AND m.revoked_at IS NULL
           AND (a.mode<>'attended' OR a.allow_control)
         RETURNING m.id)
       INSERT INTO audit_events(account_id,machine_id,action)
       SELECT $2,id,CASE WHEN $3 THEN 'machine.access.attended' ELSE 'machine.access.control-off' END FROM lowered RETURNING machine_id`,
      [path.data.id, account, attended],
    );
    // Nothing to lower is still a success: the computer is already at or below that level.
    return { ok: true, changed: (result.rowCount ?? 0) > 0 };
  });

  // After how long without use the owner's own connection ends. The computer keeps to it, also while connected.
  app.post("/api/machines/:id/idle", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const path = z.object({ id: z.uuid() }).safeParse(request.params);
    const body = z
      .object({ minutes: z.literal(IDLE_MINUTES).nullable() })
      .strict()
      .safeParse(request.body);
    if (!path.success || !body.success)
      return reply.code(400).send({ error: "Invalid idle time" });
    const { minutes } = body.data;
    const machine = await pool.query<{ idle_end: boolean }>(
      "SELECT idle_end FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL",
      [path.data.id, account],
    );
    if (!machine.rowCount)
      return reply.code(404).send({ error: "Computer unavailable" });
    // Never promise what the computer cannot do. Turning it off is always possible.
    if (minutes !== null && !machine.rows[0]!.idle_end)
      return reply
        .code(412)
        .send({ error: "Update Beacon Remote on this computer first" });
    const changed = await pool.query(
      `WITH changed AS (
         UPDATE machines SET idle_minutes=$3 WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL
           AND idle_minutes IS DISTINCT FROM $3::smallint RETURNING id)
       INSERT INTO audit_events(account_id,machine_id,action)
       SELECT $2,id,'machine.idle.'||COALESCE($3::smallint::text,'off') FROM changed RETURNING machine_id`,
      [path.data.id, account, minutes],
    );
    return { ok: true, changed: (changed.rowCount ?? 0) > 0 };
  });

  // Removed computers leave the list, one or all of them; their activity stays.
  app.post("/api/machines/clear-removed", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const body = z.object({ id: z.uuid().optional() }).safeParse(request.body);
    if (!body.success)
      return reply.code(400).send({ error: "Invalid machine" });
    const result = await pool.query(
      `UPDATE machines SET cleared_at=now()
       WHERE account_id=$1 AND revoked_at IS NOT NULL AND ($2::uuid IS NULL OR id=$2)`,
      [account, body.data.id ?? null],
    );
    return { cleared: result.rowCount };
  });

  app.post("/api/machines/:id/revoke", async (request, reply) => {
    if (!sameOrigin(request))
      return reply.code(403).send({ error: "Origin rejected" });
    const account = await owner(request);
    if (!account) return reply.code(401).send({ error: "Sign in required" });
    const id = z.object({ id: z.uuid() }).safeParse(request.params);
    if (!id.success) return reply.code(400).send({ error: "Invalid machine" });
    const before = await pool.query<{ name: string }>(
      "SELECT name FROM machines WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND support_link_id IS NULL",
      [id.data.id, account],
    );
    const result = await pool.query(
      `WITH revoked AS (UPDATE machines SET revoked_at=COALESCE(revoked_at,now()) WHERE id=$1 AND account_id=$2 RETURNING id)
       INSERT INTO audit_events(account_id,machine_id,action) SELECT $2,id,'machine.revoked' FROM revoked RETURNING machine_id`,
      [id.data.id, account],
    );
    if (!result.rowCount)
      return reply.code(404).send({ error: "Machine unavailable" });
    if (before.rows[0])
      void tell(account, "computer-removed", [before.rows[0].name], request);
    sessionRequests.wake(id.data.id);
    await sessionRequests.endMachineSessions(id.data.id);
    await sessionRequests.endRelationshipSessions(
      await syncTeam(pool, account),
    );
    return { ok: true };
  });
  return app;
}
