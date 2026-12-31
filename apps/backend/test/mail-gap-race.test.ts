import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import type { Mail } from "../src/mail.js";
import { applyMigrations } from "../src/migrations.js";

// The gap between emails to one address is the main brake on mail flooding. Requests that arrive together must
// not all pass the "nothing sent recently" check before any of them records its email.
test(
  "a burst of requests for one address sends one sign-in link and one recovery link",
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
        PORT: 3021,
        SESSION_SECRET: randomBytes(32).toString("hex"),
        RESEND_API_KEY: "test-key-not-real",
        MAIL_FROM: "Beacon Remote <no-reply@example.test>",
      },
      {
        mailer: {
          // A provider takes a moment; the burst all arrives inside it.
          send: async (mail) => {
            await new Promise((resolve) => setTimeout(resolve, 50));
            sent.push(mail);
          },
        },
      },
    );
    await app.ready();
    const id = randomUUID();
    const email = `${id}@example.test`;
    let remote = 1;
    const post = (path: string, payload: object) =>
      app.inject({
        method: "POST",
        url: path,
        headers: { origin },
        remoteAddress: `198.18.2.${remote++}`,
        payload,
      });
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash,email_verified) VALUES ($1,$2,'x',true)",
        [id, email],
      );
      const burst = async (path: string) =>
        (
          await Promise.all(
            Array.from({ length: 6 }, () => post(path, { email })),
          )
        ).map((reply) => reply.statusCode);

      assert.deepEqual(await burst("/api/auth/link"), Array(6).fill(202));
      assert.equal(sent.length, 1);
      assert.equal(
        (await pool.query("SELECT 1 FROM signin_links WHERE email=$1", [email]))
          .rowCount,
        1,
      );

      assert.deepEqual(
        await burst("/api/account/recover/request"),
        Array(6).fill(202),
      );
      assert.equal(sent.length, 2);
      assert.equal(
        (
          await pool.query(
            "SELECT 1 FROM account_recoveries WHERE account_id=$1",
            [id],
          )
        ).rowCount,
        1,
      );
    } finally {
      await pool.query("DELETE FROM signin_links WHERE email=$1", [email]);
      await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await app.close();
      await pool.end();
    }
  },
);
