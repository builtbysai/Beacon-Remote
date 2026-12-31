import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import type { AddressInfo } from "node:net";
import { test } from "node:test";
import { Pool } from "pg";
import WebSocket from "ws";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";

test(
  "several people share one computer, one drives, and only the right ones move control",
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
      PORT: 3019,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true",
    });
    await app.listen({ host: "127.0.0.1", port: 0 });
    const port = (app.server.address() as AddressInfo).port;
    const digest = (value: string) =>
      createHash("sha256").update(value).digest("hex");
    const machine = randomUUID();
    const names = ["owner", "helper", "watcher", "stranger"] as const;
    type Name = (typeof names)[number];
    const people = Object.fromEntries(
      names.map((name) => [
        name,
        { id: randomUUID(), token: randomBytes(32).toString("base64url") },
      ]),
    ) as Record<Name, { id: string; token: string }>;
    const relationship = { helper: randomUUID(), watcher: randomUUID() };
    const sockets: WebSocket[] = [];
    let address = 1;
    const call = (who: Name, path: string, payload?: object) =>
      app.inject({
        method: payload ? "POST" : "GET",
        url: `/api/${path}`,
        headers: { origin, cookie: `remote_session=${people[who].token}` },
        remoteAddress: `198.18.3.${address++}`,
        ...(payload ? { payload } : {}),
      });
    const connect = (who: Name) =>
      who === "owner"
        ? call(who, `machines/${machine}/sessions`, {
            source: "desktop",
            capability: "desktop:control",
          })
        : call(
            who,
            `relationships/${relationship[who as "helper" | "watcher"]}/sessions`,
            {
              capability: who === "helper" ? "desktop:control" : "desktop:view",
            },
          );
    // The computer's own socket for one session: what it was told about driving, in order.
    const attach = async (session: string) => {
      const token = randomBytes(32).toString("base64url");
      await pool.query("UPDATE view_sessions SET token_hash=$2 WHERE id=$1", [
        session,
        digest(token),
      ]);
      const told: boolean[] = [];
      const socket = new WebSocket(
        `ws://127.0.0.1:${port}/api/sessions/${session}/signal?role=machine`,
        { headers: { authorization: `Bearer ${token}` } },
      );
      sockets.push(socket);
      const joined = new Promise<void>((done, fail) => {
        socket.on("error", fail);
        socket.on("message", (data) => {
          const body = JSON.parse(data.toString());
          if (body.type === "joined" || body.type === "driver")
            told.push(body.driving);
          if (body.type === "joined") done();
        });
      });
      await joined;
      await pool.query("UPDATE view_sessions SET status='active' WHERE id=$1", [
        session,
      ]);
      return told;
    };
    const settle = () => new Promise((done) => setTimeout(done, 80));
    const list = async (who: Name) =>
      (await call(who, `machines/${machine}/people`)).json() as {
        mayManage: boolean;
        people: {
          id: string;
          name: string;
          driving: boolean;
          asking: boolean;
          you: boolean;
        }[];
      };
    const give = (who: Name, person: string) =>
      call(who, `machines/${machine}/driver`, { person });
    try {
      for (const name of names) {
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x')",
          [people[name].id, `${people[name].id}@example.test`],
        );
        await pool.query(
          "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
          [digest(people[name].token), people[name].id],
        );
      }
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,'Shared fixture',$3,now())",
        [machine, people.owner.id, randomBytes(32)],
      );
      for (const [who, capability] of [
        ["helper", "desktop:control"],
        ["watcher", "desktop:view"],
      ] as const)
        await pool.query(
          "INSERT INTO support_relationships(id,machine_id,helper_account_id,capability,expires_at) VALUES ($1,$2,$3,$4,now()+interval '1 day')",
          [relationship[who], machine, people[who].id, capability],
        );

      // A computer that never said it can serve several (a phone, an older installation) keeps to one.
      const only = (await connect("owner")).json().id as string;
      assert.equal((await connect("helper")).statusCode, 409);
      await pool.query("UPDATE view_sessions SET status='ended' WHERE id=$1", [
        only,
      ]);

      await pool.query("UPDATE machines SET viewer_limit=3 WHERE id=$1", [
        machine,
      ]);
      const ids = {} as Record<"owner" | "helper" | "watcher", string>;
      const told = {} as Record<"owner" | "helper" | "watcher", boolean[]>;
      for (const who of ["owner", "helper", "watcher"] as const) {
        const response = await connect(who);
        assert.equal(response.statusCode, 200, response.body);
        ids[who] = response.json().id;
        told[who] = await attach(ids[who]);
      }
      assert.deepEqual(told, {
        owner: [true],
        helper: [false],
        watcher: [false],
      });
      assert.equal((await connect("owner")).statusCode, 409, "it is full");
      // The database refuses a second driver whatever the code does.
      await assert.rejects(
        pool.query("UPDATE view_sessions SET driving=true WHERE id=$1", [
          ids.helper,
        ]),
        /view_sessions_one_driver/,
      );

      // Those connected see each other; anyone else learns nothing.
      assert.equal((await list("watcher")).people.length, 3);
      assert.equal((await list("watcher")).mayManage, false);
      assert.equal((await list("owner")).mayManage, true);
      assert.equal(
        (await call("stranger", `machines/${machine}/people`)).statusCode,
        404,
      );
      assert.equal((await give("stranger", ids.helper)).statusCode, 404);

      // Several viewers behind one address look every few seconds: that must not spend the address's shared budget, or
      // their own connections could no longer be renewed.
      const one = "198.18.4.1";
      const from = (url: string) =>
        app.inject({
          url,
          headers: { cookie: `remote_session=${people.owner.token}` },
          remoteAddress: one,
        });
      for (let look = 0; look < 130; look++)
        assert.equal(
          (await from(`/api/machines/${machine}/people`)).statusCode,
          200,
        );
      assert.equal((await from("/api/machines")).statusCode, 200);

      // Asking changes nothing by itself, and cannot be done for someone else or by someone who may only watch.
      assert.equal((await give("helper", ids.helper)).statusCode, 403);
      const ask = (who: Name, person: string) =>
        call(who, `machines/${machine}/driver/ask`, { person });
      assert.equal((await ask("helper", ids.helper)).statusCode, 200);
      assert.equal((await ask("watcher", ids.helper)).statusCode, 403);
      assert.equal((await ask("watcher", ids.watcher)).statusCode, 403);
      assert.deepEqual(
        (await list("owner")).people.map((one) => [one.driving, one.asking]),
        [
          [true, false],
          [false, true],
          [false, false],
        ],
      );

      // Handing it over reaches the computer: the old driver first loses it, then the new one gets it.
      assert.equal((await give("owner", ids.watcher)).statusCode, 403);
      assert.equal((await give("owner", ids.helper)).statusCode, 200);
      await settle();
      assert.deepEqual(told.owner, [true, false]);
      assert.deepEqual(told.helper, [false, true]);
      assert.equal((await list("owner")).people[1]!.asking, false);
      // The owner takes it back without asking; the helper cannot take it from the owner.
      assert.equal((await give("owner", ids.owner)).statusCode, 200);
      assert.equal((await give("helper", ids.helper)).statusCode, 403);
      await settle();
      assert.deepEqual(told.helper, [false, true, false]);

      // Only the owner removes someone, and with nobody driving a person who may control takes it.
      const remove = (who: Name, person: string) =>
        call(who, `machines/${machine}/people/remove`, { person });
      assert.equal((await remove("helper", ids.watcher)).statusCode, 403);
      assert.equal((await remove("owner", ids.watcher)).statusCode, 200);
      assert.equal((await remove("owner", ids.owner)).statusCode, 200);
      assert.equal((await list("helper")).people.length, 1);
      assert.equal((await give("helper", ids.helper)).statusCode, 200);
      const activity = await pool.query(
        "SELECT action,actor_account_id FROM audit_events WHERE account_id=$1 AND action IN ('desktop.driver.changed','desktop.person.removed')",
        [people.owner.id],
      );
      assert.equal(activity.rowCount, 5);
      // Leaving is in the owner's activity with who left, and in that person's own.
      const left = await pool.query(
        "SELECT account_id,actor_account_id FROM audit_events WHERE machine_id=$1 AND action='desktop.left' ORDER BY id",
        [machine],
      );
      assert.deepEqual(
        left.rows.map((row) => [row.account_id, row.actor_account_id]),
        [
          [people.watcher.id, null],
          [people.owner.id, people.watcher.id],
          [people.owner.id, null],
        ],
      );
    } finally {
      for (const socket of sockets) socket.terminate();
      // The server's own handlers for those sockets write to the same rows: close it before deleting them,
      // or the cleanup and a handler can deadlock.
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=ANY($1::uuid[])", [
        names.map((name) => people[name].id),
      ]);
      await pool.end();
    }
  },
);
