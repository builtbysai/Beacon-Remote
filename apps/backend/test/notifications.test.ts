import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import type { Tell } from "../src/account-notices.js";
import { createTell } from "../src/account-notices.js";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { reportAvailability } from "../src/notifications.js";

const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");

test(
  "the bell shows its owner what happened, and a computer going away is told once and only when asked for",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    let mails = 0;
    const mailer = { send: async () => void mails++ };
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3022,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      { mailer, leaked: async () => false },
    );
    const [mine, theirs, computer] = [randomUUID(), randomUUID(), randomUUID()];
    const cookies: Record<string, string> = {};
    for (const id of [mine, theirs]) {
      const token = randomBytes(32).toString("base64url");
      cookies[id] = `remote_session=${token}`;
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x')",
        [id, `${id}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
        [digest(token), id],
      );
    }
    const call = (id: string, path: string, payload?: object) =>
      app.inject({
        method: payload ? "POST" : "GET",
        url: `/api/notifications${path}`,
        headers: { origin, cookie: cookies[id]! },
        ...(payload ? { payload } : {}),
      });
    const list = async (id = mine) =>
      (await call(id, "")).json().notifications as {
        id: string;
        kind: string;
        detail: string[];
        unread: boolean;
      }[];
    const failures: unknown[] = [];
    const tell: Tell = createTell(pool, mailer, origin, (error) =>
      failures.push(error),
    );
    // Only this test's account: the database is shared with other tests.
    const report = () =>
      reportAvailability(pool, async (account, kind, detail) => {
        if (account === mine) await tell(account, kind, detail);
      });
    const heard = (ago: string) =>
      pool.query(
        `UPDATE machines SET last_seen_at=now()-interval '${ago}' WHERE id=$1`,
        [computer],
      );
    try {
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,'Desk',$3,now()-interval '1 hour')",
        [computer, mine, randomBytes(32)],
      );
      assert.equal((await app.inject("/api/notifications")).statusCode, 401);
      await report();
      assert.deepEqual(await list(), [], "nothing until it is asked for");
      // Switched on while the computer is already off: not news.
      assert.equal(
        (await call(mine, "/settings", { status: true })).statusCode,
        200,
      );
      await report();
      assert.deepEqual(await list(), []);
      await heard("1 second");
      await report();
      await report();
      await heard("2 minutes");
      await report();
      assert.deepEqual(
        (await list()).map((item) => item.kind),
        ["computer-online"],
        "once, and a short silence is not news",
      );
      await heard("6 minutes");
      await report();
      const shown = await list();
      assert.equal(shown[0]!.kind, "computer-offline");
      assert.deepEqual(shown[0]!.detail, ["Desk"]);
      assert.ok(shown.every((item) => item.unread));
      assert.equal(mails, 0, "in the list only");
      // Somebody else sees none of it and cannot mark it.
      assert.deepEqual(await list(theirs), []);
      await call(theirs, "/seen", { newest: shown[0]!.id });
      assert.ok((await list())[0]!.unread);
      // What came after the list was shown stays new.
      await call(mine, "/seen", { newest: shown[1]!.id });
      assert.deepEqual(
        (await list()).map((item) => item.unread),
        [true, false],
      );
      assert.deepEqual(failures, []);
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [
        [mine, theirs],
      ]);
      await app.close();
      await pool.end();
    }
  },
);
