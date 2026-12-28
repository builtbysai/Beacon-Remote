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
import { createApp } from "../src/app.js";
import { lowDrives, space } from "../src/health.js";
import { applyMigrations } from "../src/migrations.js";
import {
  heartbeatMessage,
  type MachineHealth,
} from "../../../packages/protocol/src/index.js";

const GB = 1024 ** 3;
const report = (
  ...drives: [name: string, free: number, total: number][]
): MachineHealth => ({
  cpu: 7,
  memory: { used: 6 * GB, total: 16 * GB },
  drives: drives.map(([name, free, total]) => ({
    name,
    free: free * GB,
    total: total * GB,
  })),
  graphics: 52,
  canSleep: true,
});

test("a drive is news once, until it has room again", () => {
  const first = lowDrives([], report(["C:", 13, 238], ["D:", 300, 4000]));
  assert.deepEqual(first.low, ["C:"]);
  assert.deepEqual(first.news, [{ drive: "C:", free: 13 * GB }]);
  // Less room, or a little over the limit: the same news.
  assert.deepEqual(lowDrives(["C:"], report(["C:", 2, 238])).news, []);
  assert.deepEqual(lowDrives(["C:"], report(["C:", 22, 238])).low, ["C:"]);
  // Room again, then full again: new news.
  assert.deepEqual(lowDrives(["C:"], report(["C:", 40, 238])).low, []);
  // A drive that is unplugged is not one that has room again.
  assert.deepEqual(lowDrives(["E:"], report(["C:", 90, 238])).low, ["E:"]);
  // A tenth of a small drive counts, not 20 GB of it; recovery partitions do not count at all.
  assert.deepEqual(
    lowDrives([], report(["F:", 7, 60], ["R:", 0.1, 1])).low,
    [],
  );
  assert.deepEqual(lowDrives([], report(["F:", 5, 60])).low, ["F:"]);
  assert.equal(space(13.9 * GB), "13 GB");
  assert.equal(space(2.79 * GB), "2.7 GB");
});

test(
  "a computer's health reaches its owner only, and lock, sleep and sign out reach the computer once",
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
      PORT: 3029,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true",
    });
    await app.ready();
    const made: string[] = [];
    const person = async () => {
      const id = randomUUID();
      const token = randomBytes(32).toString("base64url");
      made.push(id);
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
        [id, `${id}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '1 hour')",
        [createHash("sha256").update(token).digest("hex"), id],
      );
      return { id, headers: { origin, cookie: `remote_session=${token}` } };
    };
    const owner = await person();
    const stranger = await person();
    const machine = randomUUID();
    const instanceId = randomUUID();
    const keys = generateKeyPairSync("ed25519");
    const beat = async (health?: unknown, status = 200) => {
      const timestamp = Date.now();
      const nonce = randomUUID();
      const response = await app.inject({
        method: "POST",
        url: "/api/agent/heartbeat",
        payload: {
          version: 1,
          machineId: machine,
          timestamp,
          nonce,
          instanceId,
          health,
          signature: sign(
            null,
            Buffer.from(
              heartbeatMessage(machine, timestamp, nonce, instanceId),
            ),
            keys.privateKey,
          ).toString("base64"),
        },
      });
      assert.equal(response.statusCode, status);
      return response.json();
    };
    const ask = async (action: string, who = owner) =>
      (
        await app.inject({
          method: "POST",
          url: `/api/machines/${machine}/${action}`,
          headers: who.headers,
          payload: {},
        })
      ).statusCode;
    const listed = async (who = owner) =>
      (
        await app.inject({
          method: "GET",
          url: "/api/machines",
          headers: who.headers,
        })
      ).json().machines;
    const notices = async () =>
      (
        await pool.query(
          "SELECT detail FROM account_notices WHERE account_id=$1 AND kind='drive-low' ORDER BY created_at",
          [owner.id],
        )
      ).rows.map((row) => row.detail);
    try {
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Desk',$3)",
        [
          machine,
          owner.id,
          (
            keys.publicKey.export({ format: "der", type: "spki" }) as Buffer
          ).subarray(12),
        ],
      );
      await beat();
      assert.equal((await listed())[0].health, null);
      const good = report(["C:", 100, 238]);
      await beat(good);
      assert.deepEqual((await listed())[0].health, good);
      assert.deepEqual((await listed())[0].lowDrives, []);
      assert.deepEqual(await listed(stranger), []);
      // One notice for one drive that fills up, however often it is reported.
      await beat(report(["C:", 13, 238]));
      await beat(report(["C:", 12, 238]));
      assert.deepEqual((await listed())[0].lowDrives, ["C:"]);
      for (let i = 0; i < 40 && !(await notices()).length; i++)
        await new Promise((done) => setTimeout(done, 25));
      assert.deepEqual(await notices(), [["Desk", "C: has 13 GB left"]]);
      // A report without health changes nothing, and names of files or shares cannot travel in one.
      await beat();
      assert.deepEqual((await listed())[0].lowDrives, ["C:"]);
      await beat({ ...good, files: ["secret.txt"] }, 400);
      await beat(
        { ...good, drives: [{ name: "\\\\server\\x", free: 1, total: 2 }] },
        400,
      );

      // Only for the owner of a computer that trusts them with control.
      assert.equal(await ask("lock"), 409);
      await pool.query(
        "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',true)",
        [machine],
      );
      assert.equal(await ask("lock", stranger), 409);
      for (const action of ["lock", "sleep", "signout", "lock"]) {
        assert.equal(await ask(action), 200);
        assert.equal(await ask(action), 429, "one at a time");
        const told = await beat();
        assert.equal(told.power.action, action);
        assert.equal(told.restart, null, "an older app must not restart");
        assert.equal((await beat()).power, null, "delivered once");
      }
      assert.equal(await ask("restart"), 200);
      const told = await beat();
      assert.equal(typeof told.restart.id, "string");
      assert.equal(told.power, null);
      assert.equal(await ask("lock"), 429, "it is about to restart");
      const actions = (
        await pool.query(
          "SELECT DISTINCT action FROM audit_events WHERE machine_id=$1 AND action LIKE 'machine.%.requested' ORDER BY 1",
          [machine],
        )
      ).rows.map((row) => row.action);
      assert.deepEqual(actions, [
        "machine.lock.requested",
        "machine.restart.requested",
        "machine.signout.requested",
        "machine.sleep.requested",
      ]);
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [made]);
      await app.close();
      await pool.end();
    }
  },
);
