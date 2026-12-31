import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import type { Mail } from "../src/mail.js";
import { applyMigrations } from "../src/migrations.js";

// A repeat sign-up must never replace the password of an account that was confirmed while it ran.
// The test holds the account row, lets the sign-up reach its password update, confirms the account
// and only then releases the row, so the interleaving is forced rather than left to timing.
test(
  "a sign-up that races the confirmation link leaves the confirmed account's password alone",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const sent: Mail[] = [];
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test" as const,
        HOST: "127.0.0.1",
        PORT: 3017,
        SESSION_SECRET: randomBytes(32).toString("hex"),
        RESEND_API_KEY: "test-key-not-real",
        MAIL_FROM: "Beacon Remote <no-reply@example.test>",
        PUBLIC_SIGNUP: "true",
      },
      { mailer: { send: async (mail) => void sent.push(mail) } },
    );
    await app.ready();
    const address = `${randomUUID()}@example.test`;
    const owner = randomBytes(24).toString("base64url");
    const other = randomBytes(24).toString("base64url");
    let remote = 1;
    const post = (path: string, payload: object) =>
      app.inject({
        method: "POST",
        url: path,
        headers: { origin },
        remoteAddress: `198.18.1.${remote++}`,
        payload,
      });
    const holder = await pool.connect();
    try {
      assert.equal(
        (await post("/api/signup", { email: address, password: owner }))
          .statusCode,
        202,
      );
      const before = sent.length;

      await holder.query("BEGIN");
      await holder.query("SELECT id FROM accounts WHERE email=$1 FOR UPDATE", [
        address,
      ]);
      const racing = post("/api/signup", { email: address, password: other });
      // Wait until the racing sign-up is blocked on its password update.
      for (let i = 0; ; i++) {
        const waiting = await pool.query(
          "SELECT 1 FROM pg_stat_activity WHERE wait_event_type='Lock' AND query LIKE 'UPDATE accounts SET password_hash%'",
        );
        if (waiting.rowCount) break;
        assert.ok(i < 200, "the sign-up never reached its update");
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      // The owner confirms the address while the sign-up waits.
      await holder.query(
        "UPDATE accounts SET email_verified=true WHERE email=$1",
        [address],
      );
      await holder.query("COMMIT");
      assert.equal((await racing).statusCode, 202);

      assert.equal(sent.length, before, "no new link for a confirmed account");
      assert.equal(
        (await post("/api/login", { email: address, password: other }))
          .statusCode,
        401,
      );
      assert.equal(
        (await post("/api/login", { email: address, password: owner }))
          .statusCode,
        200,
      );
    } finally {
      holder.release();
      await pool.query("DELETE FROM accounts WHERE email=$1", [address]);
      await app.close();
      await pool.end();
    }
  },
);
