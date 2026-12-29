import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { Pool } from "pg";
import { WebSocket } from "ws";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { VIEWER_SILENCE_MS } from "../src/sessions.js";

test(
  "only its own account replaces a viewer that vanished without closing, and never one that still answers",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const admin = new Pool({ connectionString: url });
    const schema = `vanished_${randomUUID().replaceAll("-", "")}`;
    await admin.query(`CREATE SCHEMA ${schema}`);
    const pool = new Pool({
      connectionString: url,
      options: `-c search_path=${schema}`,
    });
    let app: Awaited<ReturnType<typeof createApp>> | undefined;
    try {
      await applyMigrations(pool);
      const account = randomUUID();
      const origin = "https://remote.example.test";
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
        [account, `${account}@example.test`],
      );
      const browser = async () => {
        const token = randomBytes(32).toString("base64url");
        await pool.query(
          "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '1 hour')",
          [createHash("sha256").update(token).digest("hex"), account],
        );
        return { origin, cookie: `remote_session=${token}` };
      };
      const [lost, next] = [await browser(), await browser()];
      const machines = [randomUUID(), randomUUID()];
      for (const id of machines)
        await pool.query(
          "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,'Fixture',$3,now())",
          [id, account, randomBytes(32)],
        );
      app = await createApp(pool, {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3010,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      });
      // Real connections: an injected one never answers a ping.
      const address = (
        await app.listen({ host: "127.0.0.1", port: 0 })
      ).replace("http:", "ws:");
      const view = (id: string) =>
        new Promise<WebSocket>((resolve, reject) => {
          const socket = new WebSocket(
            `${address}/api/sessions/${id}/signal?role=viewer`,
            { headers: lost },
          );
          socket.on("open", () => resolve(socket));
          socket.on("error", reject);
        });
      const ask = (machine: string, headers: typeof lost) =>
        app!.inject({
          method: "POST",
          url: `/api/machines/${machine}/sessions`,
          headers,
          // Two devices, so each has its own allowance of requests.
          remoteAddress: headers === lost ? "127.0.0.1" : "127.0.0.2",
          payload: { source: "synthetic" },
        });
      const [gone, here] = machines as [string, string];
      const sessions = [];
      for (const machine of [gone, here]) {
        const opened = await ask(machine, lost);
        assert.equal(opened.statusCode, 200);
        const id = opened.json().id as string;
        sessions.push({ id, socket: await view(id) });
      }
      // Its network is gone: it reads nothing, answers nothing and never closes.
      sessions[0]!.socket.pause();
      assert.equal((await ask(gone, next)).statusCode, 409);
      await delay(VIEWER_SILENCE_MS + 5_000);
      await pool.query("UPDATE machines SET last_seen_at=now()");

      const taken = await ask(gone, next);
      assert.equal(taken.statusCode, 200);
      const status = async (id: string) =>
        (await pool.query("SELECT status FROM view_sessions WHERE id=$1", [id]))
          .rows[0].status;
      assert.equal(await status(sessions[0]!.id), "ended");
      assert.equal(await status(taken.json().id), "requested");
      // The ended session does not come back for the browser that had it.
      await assert.rejects(view(sessions[0]!.id));
      // A viewer that answers keeps its place, however long it has said nothing itself.
      assert.equal((await ask(here, next)).statusCode, 409);
      assert.notEqual(await status(sessions[1]!.id), "ended");
      for (const { socket } of sessions) socket.terminate();
    } finally {
      await app?.close();
      await pool.end();
      await admin.query(`DROP SCHEMA ${schema} CASCADE`);
      await admin.end();
    }
  },
);
