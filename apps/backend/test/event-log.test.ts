import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";

const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");

test(
  "events keep their order, need a signed-in browser of this site, and go with the account",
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
        PORT: 3021,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      { mailer: null, leaked: async () => false },
    );
    const account = randomUUID();
    const token = randomBytes(32).toString("base64url");
    const send = (headers: Record<string, string>, events: unknown[]) =>
      app.inject({
        method: "POST",
        url: "/api/events",
        headers,
        payload: { visit: "abcdef012345", events },
      });
    const event = (name: string, ago: number, detail = "") => ({
      name,
      ago,
      detail,
      times: 1,
    });
    const cookie = `remote_session=${token}`;
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x')",
        [account, `${account}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
        [digest(token), account],
      );
      // A full batch of the longest events fits.
      assert.equal(
        (
          await send(
            { origin, cookie },
            Array.from({ length: 200 }, (_, at) =>
              event("x".repeat(60), at, "é".repeat(160)),
            ),
          )
        ).statusCode,
        202,
      );
      await pool.query("DELETE FROM event_log WHERE account_id=$1", [account]);
      const events = [
        event("press", 900, "Add sam@example.com"),
        event("input out move", 100),
      ];
      assert.equal((await send({ origin }, events)).statusCode, 401);
      assert.equal(
        (await send({ origin: "https://other.test", cookie }, events))
          .statusCode,
        403,
      );
      assert.equal(
        (await send({ origin, cookie }, [{ ...events[0], text: "x" }]))
          .statusCode,
        400,
      );
      assert.equal((await send({ origin, cookie }, events)).statusCode, 202);
      const rows = await pool.query(
        "SELECT name,detail FROM event_log WHERE account_id=$1 ORDER BY at",
        [account],
      );
      assert.deepEqual(rows.rows, [
        { name: "press", detail: "Add <email>" },
        { name: "input out move", detail: "" },
      ]);
      await pool.query("DELETE FROM accounts WHERE id=$1", [account]);
      const left = await pool.query(
        "SELECT FROM event_log WHERE account_id=$1",
        [account],
      );
      assert.equal(left.rowCount, 0);
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=$1", [account]);
      await app.close();
      await pool.end();
    }
  },
);
