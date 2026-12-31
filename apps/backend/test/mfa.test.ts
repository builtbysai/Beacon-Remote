import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { hash } from "@node-rs/argon2";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { totp } from "../src/mfa.js";
import { countWrongPassword } from "../src/sign-in-warnings.js";
import { applyMigrations } from "../src/migrations.js";

const decode = (text: string) => {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0;
  let value = 0;
  const out: number[] = [];
  for (const character of text) {
    value = (value << 5) | alphabet.indexOf(character);
    bits += 5;
    if (bits >= 8) {
      out.push((value >>> (bits - 8)) & 255);
      bits -= 8;
    }
  }
  return Buffer.from(out);
};

test(
  "two-step sign-in: password alone starts no session, codes and recovery codes are one-time, lockout holds",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const app = await createApp(pool, {
      DATABASE_URL: url,
      WEB_ORIGIN: origin,
      NODE_ENV: "test",
      HOST: "127.0.0.1",
      PORT: 3014,
      SESSION_SECRET: randomBytes(32).toString("hex"),
    });
    await app.ready();
    const id = randomUUID();
    const email = `${id}@example.test`;
    const password = randomBytes(24).toString("base64url");
    let address = 1;
    const post = (path: string, payload: object, cookie?: string) =>
      app.inject({
        method: "POST",
        url: path,
        headers: { origin, ...(cookie ? { cookie } : {}) },
        remoteAddress: `198.51.100.${address++}`,
        payload,
      });
    const cookieOf = (response: { headers: Record<string, unknown> }) =>
      String(response.headers["set-cookie"]).split(";")[0]!;
    // Replays must submit the same code even if the wall clock crosses a step
    // between requests. Recomputing it made the replay assertion try a new code.
    const initialStep = Math.floor(Date.now() / 1000 / 30);
    const step = (offset = 0) => initialStep + offset;
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
        [id, email, await hash(password)],
      );
      // Before two-step sign-in a password is enough.
      const first = await post("/api/login", { email, password });
      assert.equal(first.statusCode, 200);
      const session = cookieOf(first);
      const other = cookieOf(await post("/api/login", { email, password }));

      const setup = (await post("/api/mfa/setup", {}, session)).json();
      assert.match(setup.otpauthUrl, /^otpauth:\/\/totp\//);
      const secret = decode(setup.secret as string);
      // The secret is encrypted at rest.
      const stored = (
        await pool.query("SELECT secret FROM account_mfa WHERE account_id=$1", [
          id,
        ])
      ).rows[0].secret as Buffer;
      assert.ok(!stored.includes(secret));

      assert.equal(
        (await post("/api/mfa/enable", { code: "000000" }, session)).statusCode,
        401,
      );
      const enabled = await post(
        "/api/mfa/enable",
        { code: totp(secret, step()) },
        session,
      );
      assert.equal(enabled.statusCode, 200);
      const recovery = enabled.json().recoveryCodes as string[];
      assert.equal(recovery.length, 10);
      // Turning it on signs out the other browsers.
      assert.equal(
        (
          await app.inject({
            method: "GET",
            url: "/api/machines",
            headers: { cookie: other },
          })
        ).statusCode,
        401,
      );
      assert.equal(
        (
          await app.inject({
            method: "GET",
            url: "/api/machines",
            headers: { cookie: session },
          })
        ).statusCode,
        200,
      );

      // The password alone now starts nothing.
      const challenge = await post("/api/login", { email, password });
      assert.equal(challenge.statusCode, 200);
      assert.equal(challenge.json().mfaRequired, true);
      assert.equal(challenge.headers["set-cookie"], undefined);
      const token = challenge.json().challenge as string;
      assert.equal(
        (
          await post("/api/login/mfa", {
            challenge: token + "x",
            code: totp(secret, step(1)),
          })
        ).statusCode,
        401,
      );
      assert.equal(
        (await post("/api/login/mfa", { challenge: token, code: "123456" }))
          .statusCode,
        401,
      );
      // The code used to turn it on cannot be replayed; the next time step works once.
      assert.equal(
        (
          await post("/api/login/mfa", {
            challenge: token,
            code: totp(secret, step()),
          })
        ).statusCode,
        401,
      );
      const good = await post("/api/login/mfa", {
        challenge: token,
        code: totp(secret, step(1)),
      });
      assert.equal(good.statusCode, 200);
      assert.equal(
        (
          await app.inject({
            method: "GET",
            url: "/api/machines",
            headers: { cookie: cookieOf(good) },
          })
        ).statusCode,
        200,
      );
      assert.equal(
        (
          await post("/api/login/mfa", {
            challenge: token,
            code: totp(secret, step(1)),
          })
        ).statusCode,
        401,
      );

      // A challenge carries one sign-in: after it, not even a recovery code opens another session with it.
      assert.equal(
        (await post("/api/login/mfa", { challenge: token, code: recovery[0]! }))
          .statusCode,
        401,
      );
      const challengeAgain = async () =>
        (await post("/api/login", { email, password })).json()
          .challenge as string;

      // A recovery code works once.
      const second = await challengeAgain();
      assert.equal(
        (
          await post("/api/login/mfa", {
            challenge: second,
            code: recovery[0]!,
          })
        ).statusCode,
        200,
      );
      assert.equal(
        (
          await post("/api/login/mfa", {
            challenge: await challengeAgain(),
            code: recovery[0]!,
          })
        ).statusCode,
        401,
      );
      // A challenge made before another sign-in no longer works after it.
      const stale = await challengeAgain();
      assert.equal(
        (
          await post("/api/login/mfa", {
            challenge: await challengeAgain(),
            code: recovery[1]!,
          })
        ).statusCode,
        200,
      );
      assert.equal(
        (await post("/api/login/mfa", { challenge: stale, code: recovery[2]! }))
          .statusCode,
        401,
      );
      const third = await challengeAgain();

      // Repeated wrong codes lock the account's second step, even for a correct code.
      for (let attempt = 0; attempt < 5; attempt++)
        await post("/api/login/mfa", { challenge: third, code: "654321" });
      assert.equal(
        (await post("/api/login/mfa", { challenge: third, code: recovery[2]! }))
          .statusCode,
        401,
      );
      // The owner is told, once however often it happens.
      const unlock = () =>
        pool.query(
          "UPDATE account_mfa SET locked_until=NULL WHERE account_id=$1",
          [id],
        );
      const warnings = async (action: string) =>
        (
          await pool.query(
            "SELECT 1 FROM audit_events WHERE account_id=$1 AND action=$2",
            [id, action],
          )
        ).rowCount;
      assert.equal(await warnings("account.signin.code-failed"), 1);
      await unlock();
      await pool.query(
        "UPDATE account_mfa SET failures=4 WHERE account_id=$1",
        [id],
      );
      await post("/api/login/mfa", { challenge: third, code: "654321" });
      assert.equal(await warnings("account.signin.code-failed"), 1);
      await unlock();

      // Wrong passwords: nothing for a few, one line for many, and a new count after a quiet quarter of an hour.
      const refused = await post("/api/login", { email, password: "wrong" });
      assert.equal(refused.statusCode, 401);
      const counted = async () =>
        (
          await pool.query(
            "SELECT failures FROM sign_in_failures WHERE account_id=$1",
            [id],
          )
        ).rows[0]?.failures;
      // The answer does not wait for the count.
      for (let wait = 0; wait < 100 && !(await counted()); wait++)
        await new Promise((resolve) => setTimeout(resolve, 20));
      assert.equal(await counted(), 1);
      for (let attempt = 0; attempt < 3; attempt++)
        await countWrongPassword(pool, id);
      await pool.query(
        "UPDATE sign_in_failures SET since=now()-interval '16 minutes' WHERE account_id=$1",
        [id],
      );
      await countWrongPassword(pool, id);
      assert.equal(await warnings("account.signin.password-failed"), 0);
      for (let attempt = 0; attempt < 9; attempt++)
        await countWrongPassword(pool, id);
      assert.equal(await warnings("account.signin.password-failed"), 1);

      // Turning it off needs the password and a code.
      const wrongPassword = await post(
        "/api/mfa/disable",
        { password: "not-the-password", code: recovery[3]! },
        session,
      );
      assert.equal(wrongPassword.statusCode, 401);
      const off = await post(
        "/api/mfa/disable",
        { password, code: recovery[3]! },
        session,
      );
      assert.equal(off.statusCode, 200);
      assert.equal(
        (await post("/api/login", { email, password })).json().ok,
        true,
      );
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await pool.end();
    }
  },
);
