import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { hash } from "@node-rs/argon2";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { totp } from "../src/mfa.js";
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

// Proving yourself again for an export, a password change or a deletion: with a wrong password the code is not
// looked at, so it is neither used up nor counted towards locking two-step sign-in.
test(
  "a wrong password does not spend the code given with it",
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
      PORT: 3023,
      SESSION_SECRET: randomBytes(32).toString("hex"),
    });
    await app.ready();
    const id = randomUUID();
    const email = `${id}@example.test`;
    const password = randomBytes(24).toString("base64url");
    let remote = 1;
    const post = (path: string, payload: object, cookie?: string) =>
      app.inject({
        method: "POST",
        url: path,
        headers: { origin, ...(cookie ? { cookie } : {}) },
        remoteAddress: `198.18.3.${remote++}`,
        payload,
      });
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
        [id, email, await hash(password)],
      );
      const signedIn = await post("/api/login", { email, password });
      const session = String(signedIn.headers["set-cookie"]).split(";")[0]!;
      const setup = (await post("/api/mfa/setup", {}, session)).json();
      const enabled = await post(
        "/api/mfa/enable",
        {
          code: totp(
            decode(setup.secret as string),
            Math.floor(Date.now() / 1000 / 30),
          ),
        },
        session,
      );
      assert.equal(enabled.statusCode, 200);
      const code = (enabled.json().recoveryCodes as string[])[0]!;

      for (let attempt = 0; attempt < 5; attempt++)
        assert.equal(
          (
            await post(
              "/api/account/export",
              { password: "not-the-password", code },
              session,
            )
          ).statusCode,
          401,
        );
      const state = (
        await pool.query(
          "SELECT failures,locked_until,cardinality(recovery) AS left FROM account_mfa WHERE account_id=$1",
          [id],
        )
      ).rows[0];
      assert.equal(state.failures, 0);
      assert.equal(state.locked_until, null);
      assert.equal(state.left, 10);
      assert.equal(
        (await post("/api/account/export", { password, code }, session))
          .statusCode,
        200,
      );
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await pool.end();
    }
  },
);
