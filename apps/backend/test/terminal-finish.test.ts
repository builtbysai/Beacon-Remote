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
import { applyMigrations } from "../src/migrations.js";
import {
  heartbeatMessage,
  terminalEndedMessage,
  terminalLingerMessage,
  type TerminalEnd,
} from "../../../packages/protocol/src/index.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

// A terminal may run on alone only while the owner allows it and everything that let it start still stands; the owner
// hears how it ended. Staying reachable while plugged in reaches only a computer that said it can.
test(
  "a terminal runs on alone only while allowed, and the owner hears how it ended",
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
      PORT: 3031,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true",
    });
    await app.ready();
    const ownerId = randomUUID();
    const strangerId = randomUUID();
    const token = randomBytes(32).toString("base64url");
    const strangerToken = randomBytes(32).toString("base64url");
    const headers = { origin, cookie: `remote_session=${token}` };
    const machine = randomUUID();
    const instanceId = randomUUID();
    const keys = generateKeyPairSync("ed25519");
    const signed = (message: string) =>
      sign(null, Buffer.from(message), keys.privateKey).toString("base64");
    const post = (path: string, payload: object, who = headers) =>
      app.inject({ method: "POST", url: path, headers: who, payload });
    const listed = async () =>
      (
        await app.inject({ method: "GET", url: "/api/machines", headers })
      ).json().machines[0];
    const beat = async (capable: boolean) => {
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
          ...(capable ? { terminalFinish: true, stayReachable: true } : {}),
          signature: signed(
            heartbeatMessage(machine, timestamp, nonce, instanceId),
          ),
        },
      });
      assert.equal(response.statusCode, 200);
      return response.json();
    };
    // A browser session and the owner's connection from it, as a sign-in lease records it.
    const connection = async () => {
      const browser = randomBytes(32).toString("base64url");
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '1 hour')",
        [sha(browser), ownerId],
      );
      const lease = randomUUID();
      const version = (
        await pool.query(
          "SELECT version FROM machine_access WHERE machine_id=$1",
          [machine],
        )
      ).rows[0].version;
      await pool.query(
        `INSERT INTO signin_leases(id,machine_id,account_id,browser_token_hash,endpoint_version,policy_version,instance_id,
           console_session_id,expires_at,ended_at)
         VALUES ($1,$2,$3,$4,1,$5,$6,1,now()+interval '1 minute',now())`,
        [lease, machine, ownerId, sha(browser), version, randomUUID()],
      );
      return { lease, browser };
    };
    const linger = async (
      lease: string,
      options: { nonce?: string; signature?: string } = {},
    ) => {
      const body = {
        machineId: machine,
        timestamp: Date.now(),
        nonce: options.nonce ?? randomUUID(),
        lease,
        untilMillis: Date.now() + 30 * 60_000,
      };
      return app.inject({
        method: "POST",
        url: "/api/agent/terminal/linger",
        payload: {
          version: 1,
          ...body,
          signature: options.signature ?? signed(terminalLingerMessage(body)),
        },
      });
    };
    const goOn = async (lease: string) => {
      const answer = await linger(lease);
      assert.equal(answer.statusCode, 200);
      return answer.json().goOn as boolean;
    };
    const ended = async (
      lease: string,
      how: TerminalEnd,
      code: number | null,
    ) => {
      const body = {
        machineId: machine,
        timestamp: Date.now(),
        nonce: randomUUID(),
        lease,
        how,
        code,
      };
      return app.inject({
        method: "POST",
        url: "/api/agent/terminal/ended",
        payload: {
          version: 1,
          ...body,
          signature: signed(terminalEndedMessage(body)),
        },
      });
    };
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture'),($3,$4,'fixture')",
        [
          ownerId,
          `${ownerId}@example.test`,
          strangerId,
          `${strangerId}@example.test`,
        ],
      );
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '1 hour'),($3,$4,now()+interval '1 hour')",
        [sha(token), ownerId, sha(strangerToken), strangerId],
      );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Desk',$3)",
        [
          machine,
          ownerId,
          (
            keys.publicKey.export({ format: "der", type: "spki" }) as Buffer
          ).subarray(12),
        ],
      );
      await pool.query(
        "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',true)",
        [machine],
      );

      // Nothing is offered or kept before the computer says it can, and the owner alone can change it.
      const before = await beat(false);
      assert.equal("stayReachable" in before, false);
      assert.equal((await listed()).canTerminalFinish, false);
      assert.equal(
        (await post(`/api/machines/${machine}/terminal-finish`, { on: true }))
          .statusCode,
        412,
      );
      assert.equal(
        (await post(`/api/machines/${machine}/stay-reachable`, { on: true }))
          .statusCode,
        412,
      );
      const capable = await beat(true);
      assert.equal(capable.stayReachable, false);
      const stranger = { origin, cookie: `remote_session=${strangerToken}` };
      assert.equal(
        (
          await post(
            `/api/machines/${machine}/terminal-finish`,
            { on: true },
            stranger,
          )
        ).statusCode,
        404,
      );
      assert.equal(
        (await post(`/api/machines/${machine}/stay-reachable`, { on: true }))
          .statusCode,
        200,
      );
      assert.equal((await beat(true)).stayReachable, true);

      // Off, a terminal may not run on.
      const first = await connection();
      assert.equal(await goOn(first.lease), false);
      assert.equal(
        (await post(`/api/machines/${machine}/terminal-finish`, { on: true }))
          .statusCode,
        200,
      );
      assert.equal(await goOn(first.lease), true);
      const shown = await listed();
      assert.equal(shown.terminalFinish, true);
      assert.ok(shown.terminalFinishingUntil > Date.now());

      // A question said twice, or not signed by this computer, is refused.
      const nonce = randomUUID();
      assert.equal((await linger(first.lease, { nonce })).statusCode, 200);
      assert.equal((await linger(first.lease, { nonce })).statusCode, 409);
      assert.equal(
        (
          await linger(first.lease, {
            signature: Buffer.alloc(64).toString("base64"),
          })
        ).statusCode,
        401,
      );

      // The owner's Stop ends the terminal that runs now; a later one may run on.
      assert.equal(
        (await post(`/api/machines/${machine}/terminal/stop`, {})).statusCode,
        200,
      );
      assert.equal(await goOn(first.lease), false);
      await new Promise((resolve) => setTimeout(resolve, 20));
      const second = await connection();
      assert.equal(await goOn(second.lease), true);

      // Signing that browser out ends it.
      await pool.query("DELETE FROM browser_sessions WHERE token_hash=$1", [
        sha(second.browser),
      ]);
      assert.equal(await goOn(second.lease), false);

      // A change to the computer's access ends it.
      const third = await connection();
      assert.equal(await goOn(third.lease), true);
      await pool.query(
        "UPDATE machine_access SET version=version+1 WHERE machine_id=$1",
        [machine],
      );
      assert.equal(await goOn(third.lease), false);

      // Turning the permission off ends it too.
      const fourth = await connection();
      assert.equal(await goOn(fourth.lease), true);
      assert.equal(
        (await post(`/api/machines/${machine}/terminal-finish`, { on: false }))
          .statusCode,
        200,
      );
      assert.equal(await goOn(fourth.lease), false);

      // The owner hears how it ended, and the page stops saying that one runs.
      assert.equal((await ended(fourth.lease, "finished", 3)).statusCode, 200);
      assert.equal(
        (await ended(second.lease, "stopped", null)).statusCode,
        200,
      );
      const notices = (
        await pool.query(
          "SELECT kind,detail FROM account_notices WHERE account_id=$1 AND kind LIKE 'terminal-%' ORDER BY created_at",
          [ownerId],
        )
      ).rows;
      assert.deepEqual(notices, [
        { kind: "terminal-finished", detail: ["Desk", "Exit code 3"] },
        { kind: "terminal-stopped", detail: ["Desk", "It was stopped"] },
      ]);
      assert.equal((await listed()).terminalFinishingUntil, null);
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [
        [ownerId, strangerId],
      ]);
      await pool.end();
    }
  },
);
