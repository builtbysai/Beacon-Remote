import assert from "node:assert/strict";
import {
  createHash,
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
} from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createTell } from "../src/account-notices.js";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { reportAvailability } from "../src/notifications.js";
import { alertPhones, alertsMessage, alertsWait } from "../src/phone-alerts.js";

test(
  "a phone shows only the alerts its account's owner chose for it, each once, and rests in quiet hours",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const knocks: [string, boolean][] = [];
    let google = true;
    const push = {
      wake: async () => true,
      alert: async (id: string, urgent: boolean) => {
        knocks.push([id, urgent]);
        return google;
      },
    };
    const origin = "https://remote.example.test";
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3024,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      { push },
    );
    const failures: unknown[] = [];
    const tell = createTell(
      pool,
      null,
      origin,
      (error) => failures.push(error),
      (account) => alertPhones(pool, push, account),
    );
    const [mine, theirs] = [randomUUID(), randomUUID()];
    const cookies: Record<string, string> = {};
    const phone = { id: randomUUID(), keys: generateKeyPairSync("ed25519") };
    const computer = randomUUID();
    const choose = (body: object, who = mine, machine = phone.id) =>
      app.inject({
        method: "POST",
        url: `/api/machines/${machine}/alerts`,
        headers: { origin, cookie: cookies[who]!, "x-time-zone": "UTC" },
        payload: body,
      });
    const ask = async (
      shown: string[] = [],
      signer = phone.keys.privateKey,
      nonce: string = randomUUID(),
    ) => {
      const timestamp = Date.now();
      return app.inject({
        method: "POST",
        url: "/api/agent/alerts",
        payload: {
          version: 1,
          machineId: phone.id,
          timestamp,
          nonce,
          shown,
          signature: sign(
            null,
            Buffer.from(alertsMessage(phone.id, timestamp, nonce, shown)),
            signer,
          ).toString("base64url"),
        },
      });
    };
    const waiting = async (...shown: string[]) =>
      (await ask(shown)).json().alerts as {
        id: string;
        category: string;
        title: string;
        text: string;
      }[];
    const all = {
      security: true,
      devices: true,
      people: true,
      prompts: false,
      quiet: null,
    };
    try {
      for (const id of [mine, theirs]) {
        const token = randomBytes(32).toString("base64url");
        cookies[id] = `remote_session=${token}`;
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x')",
          [id, `${id}@example.test`],
        );
        await pool.query(
          "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
          [createHash("sha256").update(token).digest("hex"), id],
        );
      }
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,phone,last_seen_at) VALUES ($1,$2,'Phone',$3,true,now()-interval '1 hour'),($4,$2,'Desk',$5,false,now()-interval '1 hour')",
        [
          phone.id,
          mine,
          phone.keys.publicKey
            .export({ type: "spki", format: "der" })
            .subarray(-32),
          computer,
          randomBytes(32),
        ],
      );
      await pool.query(
        "INSERT INTO push_registrations(machine_id,token) VALUES ($1,$2)",
        [phone.id, randomBytes(20).toString("hex")],
      );
      // Paired alone, a phone learns nothing about the account.
      await tell(mine, "password-changed");
      assert.deepEqual(await waiting(), []);
      assert.equal(knocks.length, 0);
      // Only the account's owner chooses, and only for a phone.
      assert.equal((await choose(all, theirs)).statusCode, 404);
      assert.equal((await choose(all, mine, computer)).statusCode, 404);
      // A phone that is here only for one support session is never sent the account's alerts.
      const link = randomUUID();
      const visiting = randomUUID();
      await pool.query(
        `INSERT INTO support_links(id,account_id,token_hash,capability,expires_at,claimed_at)
         VALUES ($1,$2,$3,'desktop:view',now()+interval '1 hour',now())`,
        [link, mine, randomBytes(16).toString("hex")],
      );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,phone,support_link_id) VALUES ($1,$2,'Visiting phone',$3,true,$4)",
        [visiting, mine, randomBytes(32), link],
      );
      assert.equal((await choose(all, mine, visiting)).statusCode, 404);
      await pool.query("DELETE FROM machines WHERE id=$1", [visiting]);
      assert.equal(
        (await choose({ ...all, quiet: { from: 7, to: 7 } })).statusCode,
        400,
      );
      assert.equal((await choose(all)).statusCode, 200);
      assert.deepEqual(await waiting(), [], "nothing from before the choice");

      await tell(mine, "password-changed");
      await tell(mine, "computer-offline", ["Desk"]);
      await tell(mine, "computer-online", ["Phone"]);
      await tell(theirs, "password-changed");
      // Knocked without waiting for it.
      await new Promise((done) => setTimeout(done, 100));
      assert.deepEqual(knocks[0], [phone.id, true]);
      const stranger = generateKeyPairSync("ed25519").privateKey;
      assert.equal((await ask([], stranger)).statusCode, 401);
      const nonce = randomUUID();
      assert.equal(
        (await ask([], phone.keys.privateKey, nonce)).statusCode,
        200,
      );
      assert.equal(
        (await ask([], phone.keys.privateKey, nonce)).statusCode,
        409,
      );
      const two = await waiting();
      assert.deepEqual(
        two.map(({ category, title, text }) => [category, title, text]),
        [
          ["security", "Your password was changed", ""],
          ["devices", "A device went offline", "Desk"],
        ],
      );
      // Said to be shown, they are not handed out again; what is not said is.
      assert.equal((await waiting(two[0]!.id)).length, 1);
      assert.deepEqual(await waiting(two[0]!.id, two[1]!.id), []);
      assert.equal(await alertsWait(pool, phone.id), false);

      // Quiet hours hold back all but the account's safety, and hand the rest out afterwards.
      const hour = new Date().getUTCHours();
      const quiet = { from: hour, to: (hour + 2) % 24 };
      assert.equal((await choose({ ...all, quiet })).statusCode, 200);
      knocks.length = 0;
      await tell(mine, "helper-connected", ["Desk", "sam@example.test"]);
      await new Promise((done) => setTimeout(done, 100));
      assert.equal(knocks.length, 0);
      assert.deepEqual(await waiting(), []);
      await tell(mine, "code-failed");
      const [urgent, ...more] = await waiting();
      assert.deepEqual([urgent!.category, more], ["security", []]);
      // Shown, it does not take the one that is held back along with it.
      assert.deepEqual(await waiting(urgent!.id), []);
      await pool.query(
        "UPDATE phone_alerts SET quiet_from=$2,quiet_to=$3 WHERE machine_id=$1",
        [phone.id, (hour + 2) % 24, (hour + 4) % 24],
      );
      // The end of quiet hours knocks by itself, again if Google was not told, and then no more.
      const sweep = async () => {
        knocks.length = 0;
        await alertPhones(pool, push);
        return knocks.filter(([id]) => id === phone.id);
      };
      google = false;
      assert.deepEqual(await sweep(), [[phone.id, false]]);
      google = true;
      assert.deepEqual(await sweep(), [[phone.id, false]]);
      assert.deepEqual(await sweep(), []);
      assert.deepEqual(
        (await waiting()).map(({ category }) => category),
        ["people"],
      );

      // A connected phone hears it with its presence: no push.
      knocks.length = 0;
      await pool.query("UPDATE machines SET last_seen_at=now() WHERE id=$1", [
        phone.id,
      ]);
      await alertPhones(pool, push, mine);
      assert.equal(knocks.length, 0);
      assert.equal(await alertsWait(pool, phone.id), true);

      // Choosing "devices" is enough to be told, and one that is off already is not news.
      await choose(all);
      const told: string[] = [];
      const report = () =>
        reportAvailability(pool, async (account, kind) => {
          if (account === mine) told.push(kind);
        });
      await report();
      assert.deepEqual(told, []);
      await pool.query("UPDATE machines SET last_seen_at=now() WHERE id=$1", [
        computer,
      ]);
      await report();
      assert.deepEqual(told, ["computer-online"]);

      // Switched off, or removed: nothing more.
      await tell(mine, "password-changed");
      await choose({ ...all, security: false, devices: false, people: false });
      await tell(mine, "password-changed");
      assert.deepEqual(await waiting(), []);
      await choose(all);
      await pool.query("UPDATE machines SET revoked_at=now() WHERE id=$1", [
        phone.id,
      ]);
      assert.equal((await ask()).statusCode, 401);
      assert.deepEqual(failures, []);
    } finally {
      await app.close();
      await pool.query("DELETE FROM machines WHERE account_id=$1", [mine]);
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [
        [mine, theirs],
      ]);
      await pool.end();
    }
  },
);
