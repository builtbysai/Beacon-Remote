import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { purgeStale } from "../src/retention.js";
import { noteChanges } from "../src/timeline.js";

const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");

test(
  "the owner sees since when a computer is gone, how it went, and whether its network went with it",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const app = await createApp(pool, {
      DATABASE_URL: url,
      WEB_ORIGIN: "https://remote.example.test",
      NODE_ENV: "test",
      HOST: "127.0.0.1",
      PORT: 3022,
      SESSION_SECRET: randomBytes(32).toString("hex"),
    });
    const [mine, theirs, desk, near] = [
      randomUUID(),
      randomUUID(),
      randomUUID(),
      randomUUID(),
    ];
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
    for (const id of [desk, near]) {
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,lan_key,public_ip_hash) VALUES ($1,$2,'PC',$3,'aa','bb')",
        [id, mine, randomBytes(32)],
      );
      await pool.query(
        "INSERT INTO boot_agents(machine_id,public_key,state,state_since) VALUES ($1,$2,'starting',now()-interval '1 hour')",
        [id, randomBytes(32)],
      );
    }
    /** What the server last heard: seconds ago from the app and from the status service, and that service's word. */
    const heard = async (
      id: string,
      app: number,
      service: number,
      state = "starting",
    ) => {
      await pool.query(
        "UPDATE machines SET last_seen_at=now()-make_interval(secs=>$2) WHERE id=$1",
        [id, app],
      );
      await pool.query(
        "UPDATE boot_agents SET last_seen_at=now()-make_interval(secs=>$2),state=$3 WHERE machine_id=$1",
        [id, service, state],
      );
      await noteChanges(pool, id);
    };
    const look = (account = mine, id = desk) =>
      app.inject({
        url: `/api/machines/${id}/timeline`,
        headers: { cookie: cookies[account]! },
      });
    const states = async () =>
      ((await look()).json().changes as { state: string }[]).map(
        ({ state }) => state,
      );
    try {
      await heard(desk, 1, 1);
      await heard(desk, 1, 1);
      assert.deepEqual(await states(), ["online"], "only changes are kept");

      // Silent for a minute says nothing yet; then it counts from when it was last heard.
      await heard(desk, 60, 60);
      assert.deepEqual(await states(), ["online"]);
      await heard(near, 1, 1);
      await heard(desk, 600, 600);
      const lost = (await look()).json();
      assert.equal(lost.changes[0].state, "silent");
      assert.ok(Date.now() - Date.parse(lost.changes[0].at) > 590_000);
      assert.equal(lost.others, "there", "the network around it still works");
      assert.equal(lost.signsOff, true);

      await heard(near, 590, 590);
      assert.equal((await look()).json().others, "silent");
      await heard(near, 9000, 9000);
      assert.equal((await look()).json().others, null, "went on its own day");
      await heard(near, 590, 590, "off");
      assert.equal(
        (await look()).json().others,
        null,
        "that one was shut down",
      );

      await heard(desk, 600, 1);
      assert.equal(
        (await states())[0],
        "app",
        "Windows runs, the app does not",
      );
      await heard(desk, 1, 1);
      await heard(desk, 20, 20, "asleep");
      const asleep = (await look()).json();
      assert.equal(asleep.changes[0].state, "asleep");
      assert.equal(asleep.others, null);
      await heard(desk, 9000, 1, "signed-out");
      assert.deepEqual(await states(), [
        "windows",
        "asleep",
        "online",
        "app",
        "silent",
        "online",
      ]);

      assert.equal((await look(theirs)).statusCode, 404);
      assert.equal(
        (await app.inject({ url: `/api/machines/${desk}/timeline` }))
          .statusCode,
        401,
      );

      // After a week only the latest is left, which says since when it is as it is.
      await pool.query(
        "UPDATE machine_timeline SET at=now()-interval '8 days' WHERE machine_id=$1",
        [desk],
      );
      await purgeStale(pool);
      assert.deepEqual(await states(), ["windows"]);
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [
        [mine, theirs],
      ]);
      await pool.end();
    }
  },
);
