import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { recordError, scrub, serverFailure } from "../src/error-reports.js";
import { applyMigrations } from "../src/migrations.js";

test("a report keeps the place in the program and loses who and what", () => {
  const cleaned = scrub(
    "at C:\\Users\\Sam Smith\\AppData\\a.rs:10 for sam@example.com from 203.0.113.9 " +
      "https://x.test/assets/index-Ab12.js?key=secret:4:20 id 0b8f6c1e-2d4a-4f6b-8c1d-9e2f3a4b5c6d " +
      "token q7Yk2mN8pR4sT6vW9xZ1aB3cD5eF7gH9jK0L",
  );
  for (const secret of ["Sam", "sam@", "203.0", "secret", "0b8f6c1e", "q7Yk"])
    assert.ok(!cleaned.includes(secret), `${secret} is still in: ${cleaned}`);
  assert.match(cleaned, /a\.rs:10/);
  assert.match(cleaned, /index-Ab12\.js:4:20/);
  const failure = serverFailure(new Error("Key (email)=(a@b.c)"), "/api/x");
  assert.ok(!JSON.stringify(failure).includes("Key"));
  assert.match(failure.place, /error-reports\.test/);
});

test(
  "the same failure is one row with a count, and other sites cannot report",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3020,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      { mailer: null, leaked: async () => false },
    );
    const mark = `probe ${randomBytes(4).toString("hex")}`;
    const send = (source: string, headers: Record<string, string>) =>
      app.inject({
        method: "POST",
        url: "/api/error-reports",
        headers,
        payload: {
          source,
          kind: "crash",
          build: "1",
          message: mark,
          place: "at a.js:1:2",
        },
      });
    try {
      assert.equal((await send("web", { origin })).statusCode, 202);
      assert.equal((await send("web", { origin })).statusCode, 202);
      assert.equal((await send("app", {})).statusCode, 202);
      assert.equal(
        (await send("web", { origin: "https://other.test" })).statusCode,
        400,
      );
      assert.equal(
        (await send("app", { origin: "https://other.test" })).statusCode,
        400,
      );
      assert.equal((await send("server", {})).statusCode, 400);
      const rows = await pool.query(
        "SELECT source,times FROM error_reports WHERE message=$1 ORDER BY source",
        [mark],
      );
      assert.deepEqual(rows.rows, [
        { source: "app", times: 1 },
        { source: "web", times: 2 },
      ]);
      await recordError(pool, {
        source: "server",
        kind: "error",
        build: "a".repeat(40),
        message: mark,
        place: "",
      });
      const stored = await pool.query(
        "SELECT build FROM error_reports WHERE message=$1 AND source='server'",
        [mark],
      );
      assert.equal(stored.rows[0].build, "a".repeat(12));
    } finally {
      await pool.query("DELETE FROM error_reports WHERE message=$1", [mark]);
      await app.close();
      await pool.end();
    }
  },
);
