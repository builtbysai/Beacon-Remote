import assert from "node:assert/strict";
import {
  createHash,
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
} from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { createGoogle } from "../src/google.js";
import type { Mail } from "../src/mail.js";
import { applyMigrations } from "../src/migrations.js";
import { totp } from "../src/mfa.js";

const origin = "https://remote.example.test";
const sha = (value: string | Buffer) =>
  createHash("sha256").update(value).digest();

/** A passkey in software: ES256, user verified, no attestation. */
function softPasskey(verified = true) {
  const id = randomBytes(32);
  const { privateKey, publicKey } = generateKeyPairSync("ec", {
    namedCurve: "P-256",
  });
  const jwk = publicKey.export({ format: "jwk" });
  let counter = 0;
  // The account's handle, as the browser keeps it from the registration options; sent back with each sign-in.
  let handle: string | undefined;
  const client = (
    type: string,
    challenge: string,
    from: string,
    more: object = {},
  ) => Buffer.from(JSON.stringify({ type, challenge, origin: from, ...more }));
  const head = (flags: number, rp: string) => {
    const count = Buffer.alloc(4);
    count.writeUInt32BE(++counter);
    return Buffer.concat([
      sha(rp),
      Buffer.from([flags | (verified ? 4 : 0) | 1]),
      count,
    ]);
  };
  const common = {
    id: id.toString("base64url"),
    rawId: id.toString("base64url"),
    type: "public-key",
    clientExtensionResults: {},
  };
  return {
    id: common.id,
    get handle() {
      return handle;
    },
    register(challenge: string, userHandle?: string) {
      handle = userHandle;
      const key = Buffer.concat([
        Buffer.from("a5010203262001215820", "hex"),
        Buffer.from(jwk.x!, "base64url"),
        Buffer.from("225820", "hex"),
        Buffer.from(jwk.y!, "base64url"),
      ]);
      const data = Buffer.concat([
        head(0x40, "remote.example.test"),
        Buffer.alloc(16),
        Buffer.from([0, id.length]),
        id,
        key,
      ]);
      const attestation = Buffer.concat([
        Buffer.from(
          "a363666d74646e6f6e656761747453746d74a068617574684461746158",
          "hex",
        ),
        Buffer.from([data.length]),
        data,
      ]);
      return {
        ...common,
        response: {
          clientDataJSON: client("webauthn.create", challenge, origin).toString(
            "base64url",
          ),
          attestationObject: attestation.toString("base64url"),
          transports: ["internal"],
        },
      };
    },
    login(
      challenge: string,
      from = origin,
      {
        userHandle = handle,
        clientData = {},
        replayCounter,
      }: {
        userHandle?: string;
        clientData?: object;
        replayCounter?: number;
      } = {},
    ) {
      if (replayCounter !== undefined) counter = replayCounter - 1;
      const data = head(0, "remote.example.test");
      const said = client("webauthn.get", challenge, from, clientData);
      return {
        ...common,
        response: {
          clientDataJSON: said.toString("base64url"),
          authenticatorData: data.toString("base64url"),
          signature: sign(
            "sha256",
            Buffer.concat([data, sha(said)]),
            privateKey,
          ).toString("base64url"),
          ...(userHandle ? { userHandle } : {}),
        },
      };
    },
  };
}

/** Emails about a change go out after the answer. */
async function until(ready: () => boolean) {
  for (let tries = 0; !ready() && tries < 100; tries++)
    await new Promise((done) => setTimeout(done, 20));
  assert.ok(ready());
}

test(
  "a passkey, Google and an emailed link sign in, and none of them opens someone else's account",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const sent: Mail[] = [];
    const config = {
      DATABASE_URL: url,
      WEB_ORIGIN: origin,
      NODE_ENV: "test" as const,
      HOST: "127.0.0.1",
      PORT: 3018,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      RESEND_API_KEY: "test-key-not-real",
      MAIL_FROM: "Beacon Remote <no-reply@example.test>",
      PUBLIC_SIGNUP: "true" as const,
      SIGNUPS_PER_DAY: 10000,
      GOOGLE_CLIENT_ID: "remote-client-id",
      GOOGLE_CLIENT_SECRET: "remote-client-secret",
    };
    // Google's side: what the next token says. The nonce comes from the address the browser was sent to.
    let person: Record<string, unknown> = {};
    let nonce = "";
    const asked: URLSearchParams[] = [];
    const google = createGoogle(config, async (_url, init) => {
      asked.push(init!.body as URLSearchParams);
      const claims = {
        iss: "https://accounts.google.com",
        aud: "remote-client-id",
        exp: Date.now() / 1000 + 3600,
        email_verified: true,
        nonce,
        ...person,
      };
      return Response.json({
        id_token: `e30.${Buffer.from(JSON.stringify(claims)).toString("base64url")}.x`,
      });
    });
    const app = await createApp(pool, config, {
      mailer: { send: async (mail) => void sent.push(mail) },
      google,
      leaked: async (password) => password === "password123",
    });
    await app.ready();
    let remote = 1;
    const made: string[] = [];
    const address = () => {
      const value = `${randomUUID()}@example.test`;
      made.push(value);
      return value;
    };
    const cookiesOf = (response: {
      cookies: { name: string; value: string }[];
    }) =>
      response.cookies.map(({ name, value }) => `${name}=${value}`).join("; ");
    const post = (path: string, payload: object = {}, cookie = "") =>
      app.inject({
        method: "POST",
        url: `/api/${path}`,
        headers: { origin, ...(cookie ? { cookie } : {}) },
        remoteAddress: `198.18.1.${(remote++ % 250) + 1}`,
        payload,
      });
    const link = (mail: Mail | undefined) =>
      /#login=([A-Za-z0-9_-]{43})/.exec(mail!.text)![1]!;
    // The newest link sent to that address: an account notice sent in the background may land after it.
    const byLink = async (email: string) => {
      assert.equal((await post("auth/link", { email })).statusCode, 202);
      const mail = [...sent]
        .reverse()
        .find((one) => one.to === email && /#login=/.test(one.text));
      return post("auth/link/use", { token: link(mail) });
    };
    const viaGoogle = async (who: object, session = "", connect = false) => {
      const start = await post(
        "auth/google/start",
        connect ? { connect } : {},
        session,
      );
      if (start.statusCode !== 200) return start;
      const to = new URL(start.json().url);
      nonce = to.searchParams.get("nonce")!;
      person = { ...who };
      return app.inject({
        method: "GET",
        url: `/api/auth/google/callback?state=${to.searchParams.get("state")}&code=one`,
        headers: { cookie: cookiesOf(start) },
        remoteAddress: `198.18.2.${(remote++ % 250) + 1}`,
      });
    };
    const result = (response: { headers: Record<string, unknown> }) =>
      String(response.headers.location).split("#google=")[1];
    try {
      // --- Emailed link: makes the account, works once, and is limited to one a minute for each address.
      const first = address();
      const signedIn = await byLink(first);
      assert.equal(signedIn.statusCode, 200);
      const session = cookiesOf(signedIn);
      assert.match(session, /remote_session=/);
      assert.equal(
        (await post("auth/link/use", { token: link(sent.at(-1)) })).statusCode,
        403,
      );
      await post("auth/link", { email: first });
      const count = sent.length;
      await post("auth/link", { email: first });
      assert.equal(sent.length, count, "no second email within a minute");
      const late = link(sent.at(-1));
      await pool.query(
        "UPDATE signin_links SET expires_at=now() WHERE email=$1",
        [first],
      );
      assert.equal(
        (await post("auth/link/use", { token: late })).statusCode,
        403,
      );

      // It has no password, and nothing typed there works.
      assert.equal(
        (await post("login", { email: first, password: "!" })).statusCode,
        401,
      );

      // --- Someone who typed the address first keeps nothing once its owner proves it.
      const squatted = address();
      const squatter = "a-long-squatter-password";
      assert.equal(
        (await post("signup", { email: squatted, password: squatter }))
          .statusCode,
        202,
      );
      assert.equal((await byLink(squatted)).statusCode, 200);
      assert.equal(
        (await post("login", { email: squatted, password: squatter }))
          .statusCode,
        401,
      );

      // --- Password fallback: 8 characters, and none from a known leak.
      const leaked = await post("signup", {
        email: address(),
        password: "password123",
      });
      assert.equal(leaked.statusCode, 422);
      assert.equal(
        (await post("signup", { email: address(), password: "sevench" }))
          .statusCode,
        400,
      );

      // --- Passkey: added by a browser that just signed in, then signs in by itself.
      const key = softPasskey();
      const options = await post("auth/passkey/new", {}, session);
      assert.equal(options.statusCode, 200);
      const both = `${session}; ${cookiesOf(options)}`;
      assert.equal(
        (
          await post(
            "auth/passkey/add",
            {
              name: "Test",
              response: key.register(
                options.json().challenge,
                options.json().user.id,
              ),
            },
            both,
          )
        ).statusCode,
        200,
      );
      await until(() => /passkey was added/.test(sent.at(-1)!.subject));
      assert.match(sent.at(-1)!.text, /Passkey “Test”/);
      const login = async (
        passkey: ReturnType<typeof softPasskey>,
        from?: string,
        more?: Parameters<ReturnType<typeof softPasskey>["login"]>[2],
      ) => {
        const start = await post("auth/passkey/options");
        const answer = passkey.login(start.json().challenge, from, more);
        const cookie = cookiesOf(start);
        return {
          answer,
          cookie,
          reply: await post("auth/passkey/login", answer, cookie),
        };
      };
      const good = await login(key);
      assert.equal(good.reply.statusCode, 200);
      assert.match(cookiesOf(good.reply), /remote_session=/);
      // The same answer again, another site, an unknown key, and one that did not check the person.
      assert.equal(
        (await post("auth/passkey/login", good.answer, good.cookie)).statusCode,
        401,
      );
      assert.equal(
        (await login(key, "https://evil.example.test")).reply.statusCode,
        401,
      );
      assert.equal((await login(softPasskey())).reply.statusCode, 401);
      // Without the account's handle, with another account's handle, inside another site's frame, and with a counter
      // that went back: each is refused, and none of them spends the passkey.
      assert.equal(
        (await login(key, undefined, { userHandle: "" })).reply.statusCode,
        401,
      );
      assert.equal(
        (
          await login(key, undefined, {
            userHandle: Buffer.from(
              randomUUID().replaceAll("-", ""),
              "hex",
            ).toString("base64url"),
          })
        ).reply.statusCode,
        401,
      );
      assert.equal(
        (await login(key, undefined, { clientData: { crossOrigin: true } }))
          .reply.statusCode,
        401,
      );
      assert.equal(
        (
          await login(key, undefined, {
            clientData: { topOrigin: "https://evil.example.test" },
          })
        ).reply.statusCode,
        401,
      );
      assert.equal(
        (await login(key, undefined, { replayCounter: 1 })).reply.statusCode,
        401,
      );
      // Two answers made with the same counter, sent at once on two challenges: only one signs in.
      {
        const [one, two] = [
          await post("auth/passkey/options"),
          await post("auth/passkey/options"),
        ];
        const first = key.login(one.json().challenge, undefined, {
          replayCounter: 500,
        });
        const second = key.login(two.json().challenge, undefined, {
          replayCounter: 500,
        });
        const codes = (
          await Promise.all([
            post("auth/passkey/login", first, cookiesOf(one)),
            post("auth/passkey/login", second, cookiesOf(two)),
          ])
        ).map((answer) => answer.statusCode);
        assert.deepEqual(codes.sort(), [200, 401]);
      }
      // Two sign-in pages open at once: the first page's challenge still works after the second asked for its own.
      {
        const [older, newer] = [
          await post("auth/passkey/options"),
          await post("auth/passkey/options"),
        ];
        assert.equal(
          (
            await post(
              "auth/passkey/login",
              key.login(older.json().challenge, undefined, {
                replayCounter: 600,
              }),
              cookiesOf(newer),
            )
          ).statusCode,
          200,
        );
      }
      // A challenge is good for ten minutes and no longer.
      {
        const start = await post("auth/passkey/options");
        const answer = key.login(start.json().challenge, undefined, {
          replayCounter: 1000,
        });
        const realNow = Date.now;
        Date.now = () => realNow() + 10 * 60_000 + 1000;
        try {
          assert.equal(
            (await post("auth/passkey/login", answer, cookiesOf(start)))
              .statusCode,
            401,
          );
        } finally {
          Date.now = realNow;
        }
      }
      assert.equal((await login(key)).reply.statusCode, 200);

      // --- Names: given when added, changed later, and only by the passkey's own account.
      assert.equal(
        (
          await post(
            "auth/passkey/rename",
            { passkey: key.id, name: "  Work laptop  " },
            session,
          )
        ).statusCode,
        200,
      );
      const listed = await app.inject({
        method: "GET",
        url: "/api/auth/methods",
        headers: { cookie: session },
      });
      assert.deepEqual(
        listed.json().passkeys.map((one: { name: string }) => one.name),
        ["Work laptop"],
      );
      assert.equal(
        (
          await post(
            "auth/passkey/rename",
            { passkey: key.id, name: " " },
            session,
          )
        ).statusCode,
        400,
      );
      const stranger = cookiesOf(await byLink(address()));
      assert.equal(
        (
          await post(
            "auth/passkey/rename",
            { passkey: key.id, name: "Mine now" },
            stranger,
          )
        ).statusCode,
        404,
      );
      assert.equal(
        (await post("auth/methods/remove", { passkey: key.id }, stranger))
          .statusCode,
        404,
      );
      // Another account cannot confirm itself with this passkey either.
      assert.equal(
        (await post("auth/passkey/confirm/options", {}, stranger)).statusCode,
        404,
      );

      const careless = softPasskey(false);
      const again = await post("auth/passkey/new", {}, session);
      assert.equal(
        (
          await post(
            "auth/passkey/add",
            {
              name: "Test",
              response: careless.register(again.json().challenge),
            },
            `${session}; ${cookiesOf(again)}`,
          )
        ).statusCode,
        400,
      );

      // --- An old browser session cannot add a way in, or delete an account that has no password.
      const stale = async () =>
        pool.query(
          "UPDATE browser_sessions SET authenticated_at=now()-interval '11 minutes' WHERE account_id=(SELECT id FROM accounts WHERE email=$1)",
          [first],
        );
      await stale();
      assert.equal(
        (await post("auth/passkey/new", {}, session)).statusCode,
        403,
      );
      assert.equal((await viaGoogle({}, session, true)).statusCode, 403);
      assert.equal(
        (await post("auth/methods/remove", { passkey: key.id }, session))
          .statusCode,
        403,
      );
      assert.equal(
        (await post("account/delete", { confirm: "DELETE" }, session))
          .statusCode,
        403,
      );

      // --- Confirming with a passkey gives this browser a new, recent session, as signing in with it would.
      const confirmWith = async (
        passkey: ReturnType<typeof softPasskey>,
        cookie: string,
        more?: Parameters<ReturnType<typeof softPasskey>["login"]>[2],
      ) => {
        const start = await post("auth/passkey/confirm/options", {}, cookie);
        assert.equal(start.statusCode, 200);
        assert.deepEqual(
          start.json().allowCredentials.map((one: { id: string }) => one.id),
          [key.id],
        );
        return post(
          "auth/passkey/confirm",
          passkey.login(start.json().challenge, undefined, more),
          `${cookie}; ${cookiesOf(start)}`,
        );
      };
      // Someone else's passkey, a sign-in challenge used to confirm, and no session at all do nothing.
      assert.equal((await confirmWith(softPasskey(), session)).statusCode, 401);
      {
        const start = await post("auth/passkey/options");
        assert.equal(
          (
            await post(
              "auth/passkey/confirm",
              key.login(start.json().challenge),
              `${session}; ${cookiesOf(start)}`,
            )
          ).statusCode,
          401,
        );
      }
      assert.equal(
        (await post("auth/passkey/confirm/options", {})).statusCode,
        401,
      );
      assert.equal(
        (await post("auth/passkey/new", {}, session)).statusCode,
        403,
      );
      await pool.query(
        "UPDATE browser_sessions SET viewer_key='kept-viewer-key' WHERE account_id=(SELECT id FROM accounts WHERE email=$1)",
        [first],
      );
      const confirmed = await confirmWith(key, session);
      assert.equal(confirmed.statusCode, 200);
      // It comes with a new session token: a copy of the old cookie stays as it was, and here it is gone.
      const renewed = cookiesOf(confirmed);
      assert.match(renewed, /remote_session=[A-Za-z0-9_-]{43}/);
      assert.equal(
        (await post("auth/passkey/new", {}, session)).statusCode,
        401,
      );
      assert.equal(
        (await post("auth/passkey/new", {}, renewed)).statusCode,
        200,
      );
      // The computers that approved this browser still know it.
      assert.equal(
        (
          await pool.query<{ viewer_key: string }>(
            "SELECT viewer_key FROM browser_sessions WHERE token_hash=$1",
            [
              createHash("sha256")
                .update(/remote_session=([^;]+)/.exec(renewed)![1]!)
                .digest("hex"),
            ],
          )
        ).rows[0]?.viewer_key,
        "kept-viewer-key",
      );
      await stale();

      // --- Google: a new address makes an account; the subject, not the address, is the identity.
      const googler = address();
      const who = { sub: randomUUID(), email: googler };
      const come = await viaGoogle(who);
      assert.equal(result(come), "ok");
      assert.match(cookiesOf(come), /remote_session=/);
      assert.equal(asked.at(-1)!.get("code_verifier")!.length, 43);
      assert.equal(result(await viaGoogle({ ...who, email: address() })), "ok");
      // An existing account is never joined by address alone; its owner connects Google.
      const before = await viaGoogle({ sub: randomUUID(), email: first });
      assert.equal(result(before), "connect-first");
      assert.doesNotMatch(cookiesOf(before), /remote_session=[A-Za-z0-9]/);
      const now = cookiesOf((await login(key)).reply);
      const mine = { sub: randomUUID(), email: "another@example.test" };
      assert.equal(result(await viaGoogle(who, now, true)), "used");
      assert.equal(result(await viaGoogle(mine, now, true)), "connected");
      assert.equal(result(await viaGoogle(mine)), "ok");
      // Claims that are not for this sign-in, and a callback nobody here started.
      for (const wrong of [
        { email_verified: false },
        { aud: "another-client" },
        { nonce: "another" },
        { iss: "https://evil.example.test" },
        { exp: 1 },
      ])
        assert.equal(result(await viaGoogle({ ...who, ...wrong })), "failed");
      const strange = await app.inject({
        method: "GET",
        url: `/api/auth/google/callback?state=${"a".repeat(43)}&code=one`,
      });
      assert.equal(result(strange), "failed");

      // --- Two-step sign-in still asks for its code after a link and Google; a passkey is already two steps.
      const setup = await post("mfa/setup", {}, now);
      const seed = Buffer.from(
        [...(setup.json().secret as string)]
          .map((c) =>
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"
              .indexOf(c)
              .toString(2)
              .padStart(5, "0"),
          )
          .join("")
          .match(/.{8}/g)!
          .map((bits) => parseInt(bits, 2)),
      );
      const code = totp(seed, Math.floor(Date.now() / 30000));
      assert.equal((await post("mfa/enable", { code }, now)).statusCode, 200);
      await pool.query("DELETE FROM signin_links WHERE email=$1", [first]);
      const halfway = await byLink(first);
      assert.equal(halfway.json().mfaRequired, true);
      assert.doesNotMatch(cookiesOf(halfway), /remote_session=/);
      assert.match(result(await viaGoogle(mine))!, /^code&challenge=/);
      assert.equal((await login(key)).reply.json().ok, true);

      // --- Removing: gone means gone.
      assert.equal(
        (await post("auth/methods/remove", { passkey: key.id }, now))
          .statusCode,
        200,
      );
      assert.equal((await login(key)).reply.statusCode, 401);
      assert.equal(
        (await post("auth/methods/remove", { google: true }, now)).statusCode,
        200,
      );
      assert.equal(
        result(await viaGoogle({ ...mine, email: first })),
        "connect-first",
      );
    } finally {
      await pool.query("DELETE FROM accounts WHERE email=ANY($1)", [made]);
      await pool.query("DELETE FROM signin_links WHERE email=ANY($1)", [made]);
      await app.close();
      await pool.end();
    }
  },
);
