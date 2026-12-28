import assert from "node:assert/strict";
import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
  verify,
} from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { removalPublicKey } from "../src/removal-order.js";
import {
  heartbeatMessage,
  removalOrderMessage,
  uninstallMessage,
  receiptMessage,
} from "../../../packages/protocol/src/index.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

test(
  "uninstall revokes at once, leaves one bounded instruction for the computer's own key, and ends when it confirms",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const removalSeed = randomBytes(32).toString("hex");
    const app = await createApp(pool, {
      REMOVAL_SIGNING_KEY: removalSeed,
      DATABASE_URL: url,
      WEB_ORIGIN: origin,
      NODE_ENV: "test",
      HOST: "127.0.0.1",
      PORT: 3026,
      SESSION_SECRET: randomBytes(32).toString("hex"),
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
        [sha(token), id],
      );
      return { id, headers: { origin, cookie: `remote_session=${token}` } };
    };
    const owner = await person();
    const stranger = await person();
    const keys = generateKeyPairSync("ed25519");
    const other = generateKeyPairSync("ed25519");
    const machine = randomUUID();
    const publicKey = (
      keys.publicKey.export({ format: "der", type: "spki" }) as Buffer
    ).subarray(12);
    const signWith = (key: typeof keys.privateKey, message: string) =>
      sign(null, Buffer.from(message), key).toString("base64");
    let lastNonce = "";
    const beat = (key = keys.privateKey) => {
      const timestamp = Date.now();
      const nonce = randomUUID();
      lastNonce = nonce;
      return app.inject({
        method: "POST",
        url: "/api/agent/heartbeat",
        payload: {
          version: 1,
          machineId: machine,
          timestamp,
          nonce,
          signature: signWith(key, heartbeatMessage(machine, timestamp, nonce)),
        },
      });
    };
    const done = (key = keys.privateKey) => {
      const timestamp = Date.now();
      const nonce = randomUUID();
      return app.inject({
        method: "POST",
        url: "/api/agent/uninstall-done",
        payload: {
          version: 1,
          machineId: machine,
          timestamp,
          nonce,
          signature: signWith(key, uninstallMessage(machine, timestamp, nonce)),
        },
      });
    };
    try {
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,'Desk',$3,now())",
        [machine, owner.id, publicKey],
      );
      assert.equal((await beat()).json().uninstall, undefined);

      // Disconnect keeps the computer; someone else's account cannot touch it.
      const post = (account: typeof owner, path: string) =>
        app.inject({
          method: "POST",
          url: `/api/machines/${machine}/${path}`,
          headers: account.headers,
          payload: {},
        });
      assert.equal((await post(stranger, "disconnect")).statusCode, 404);
      assert.equal((await post(stranger, "uninstall")).statusCode, 404);
      assert.equal((await post(owner, "disconnect")).statusCode, 200);
      assert.equal((await beat()).statusCode, 200);

      // Before the computer confirms, nothing but its own signature gets the instruction.
      const asked = await post(owner, "uninstall");
      assert.equal(asked.statusCode, 200);
      assert.equal(asked.json().online, true);
      assert.equal(
        (
          await pool.query("SELECT revoked_at FROM machines WHERE id=$1", [
            machine,
          ])
        ).rows[0].revoked_at === null,
        false,
      );
      const instruction = await beat();
      assert.equal(instruction.statusCode, 200);
      assert.equal(instruction.json().uninstall, true);
      assert.deepEqual(instruction.json().sessions, []);
      // The order is signed for this very request, by the server's own key and no other.
      const orderFor = (nonce: string, id = machine) =>
        Buffer.from(
          removalOrderMessage({
            origin,
            component: "host",
            machineId: id,
            componentKey: publicKey.toString("base64"),
            requestNonce: nonce,
            requestedAt: instruction.json().removal.requestedAt,
          }),
        );
      const serverKey = createPublicKey({
        key: Buffer.concat([
          Buffer.from("302a300506032b6570032100", "hex"),
          Buffer.from(removalPublicKey(removalSeed), "base64"),
        ]),
        format: "der",
        type: "spki",
      });
      const holds = (message: Buffer) =>
        verify(
          null,
          message,
          serverKey,
          Buffer.from(instruction.json().removal.signature, "base64"),
        );
      assert.ok(holds(orderFor(lastNonce)));
      assert.ok(!holds(orderFor(randomUUID())));
      assert.ok(!holds(orderFor(lastNonce, randomUUID())));
      assert.equal((await beat(other.privateKey)).statusCode, 401);
      assert.equal((await done(other.privateKey)).statusCode, 401);

      assert.equal((await done()).statusCode, 200);
      assert.equal((await beat()).json().uninstall, true);
      const notices = async () =>
        (
          await pool.query(
            "SELECT 1 FROM account_notices WHERE account_id=$1 AND kind='computer-removed'",
            [owner.id],
          )
        ).rowCount;
      assert.equal(await notices(), 0);
      let challenge = randomUUID();
      const receipt = (
        stage: "incomplete" | "finalizing" | "verified",
        key = keys.privateKey,
        requestedAt = Number(instruction.json().removal.requestedAt),
      ) => {
        const r = {
          version: 2 as const,
          machineId: machine,
          timestamp: Date.now(),
          nonce: stage === "verified" ? challenge : randomUUID(),
          stage,
          requestedAt,
        };
        return app.inject({
          method: "POST",
          url: "/api/agent/removal-receipt",
          payload: { ...r, signature: signWith(key, receiptMessage(r)) },
        });
      };
      assert.equal(
        (await receipt("incomplete", other.privateKey)).statusCode,
        401,
      );
      assert.equal(
        (await receipt("incomplete", keys.privateKey, 1)).statusCode,
        409,
      );
      assert.equal((await receipt("verified")).statusCode, 409);
      assert.equal((await receipt("incomplete")).statusCode, 200);
      const first = await receipt("finalizing");
      assert.equal(first.statusCode, 200);
      assert.equal((await receipt("verified")).statusCode, 409);
      challenge = first.json().challenge;
      await pool.query(
        "UPDATE machines SET removal_deadline=now()-interval '1 second' WHERE id=$1",
        [machine],
      );
      assert.equal((await receipt("verified")).statusCode, 409);
      const pending = await app.inject({
        method: "GET",
        url: "/api/machines",
        headers: owner.headers,
      });
      assert.equal(pending.json().machines[0].removalStage, "unknown");
      const next = await receipt("finalizing");
      assert.notEqual(next.json().challenge, challenge);
      assert.equal((await receipt("verified")).statusCode, 409);
      assert.equal(await notices(), 0);
      challenge = next.json().challenge;
      for (const response of await Promise.all([
        receipt("verified"),
        receipt("verified"),
      ]))
        assert.equal(response.statusCode, 200);
      assert.equal(
        (
          await pool.query(
            "SELECT 1 FROM audit_events WHERE machine_id=$1 AND action='machine.uninstalled'",
            [machine],
          )
        ).rowCount,
        1,
      );
      assert.equal((await beat()).statusCode, 401);
      const listed = await app.inject({
        method: "GET",
        url: "/api/machines",
        headers: owner.headers,
      });
      const row = listed.json().machines[0];
      assert.equal(row.uninstallPending, false);
      assert.equal(row.removalStage, "verified");
      assert.equal(await notices(), 1);
      assert.notEqual(row.uninstalledAt, null);

      // Removed at the device itself: it leaves the list, its sessions are over, and saying it twice changes nothing.
      await pool.query(
        "UPDATE machines SET removal_stage=NULL,revoked_at=NULL,uninstalled_at=NULL,uninstall_requested_at=NULL WHERE id=$1",
        [machine],
      );
      assert.equal((await beat()).statusCode, 200);
      assert.equal((await done(other.privateKey)).statusCode, 401);
      assert.equal((await done()).statusCode, 200);
      assert.equal((await beat()).statusCode, 401);
      assert.equal((await done()).statusCode, 401);
      const gone = await pool.query(
        "SELECT revoked_at IS NOT NULL AND uninstalled_at IS NOT NULL AS gone FROM machines WHERE id=$1",
        [machine],
      );
      assert.equal(gone.rows[0].gone, true);

      // A computer that was off for months still gets its order; one that was only revoked never does.
      const stale = randomUUID();
      const staleKeys = generateKeyPairSync("ed25519");
      await pool.query(
        `INSERT INTO machines(id,account_id,name,public_key,revoked_at,uninstall_requested_at)
         VALUES ($1,$2,'Old',$3,now(),now()-interval '31 days')`,
        [
          stale,
          owner.id,
          (
            staleKeys.publicKey.export({
              format: "der",
              type: "spki",
            }) as Buffer
          ).subarray(12),
        ],
      );
      const timestamp = Date.now();
      const nonce = randomUUID();
      const late = await app.inject({
        method: "POST",
        url: "/api/agent/heartbeat",
        payload: {
          version: 1,
          machineId: stale,
          timestamp,
          nonce,
          signature: signWith(
            staleKeys.privateKey,
            heartbeatMessage(stale, timestamp, nonce),
          ),
        },
      });
      assert.equal(late.statusCode, 200);
      assert.equal(typeof late.json().removal.signature, "string");
      await pool.query(
        "UPDATE machines SET uninstall_requested_at=NULL WHERE id=$1",
        [stale],
      );
      const again = randomUUID();
      const revoked = await app.inject({
        method: "POST",
        url: "/api/agent/heartbeat",
        payload: {
          version: 1,
          machineId: stale,
          timestamp,
          nonce: again,
          signature: signWith(
            staleKeys.privateKey,
            heartbeatMessage(stale, timestamp, again),
          ),
        },
      });
      assert.equal(revoked.statusCode, 401);
      assert.equal(revoked.json().removal, undefined);
      // Removing it is still possible after it was revoked.
      const later = await app.inject({
        method: "POST",
        url: `/api/machines/${stale}/uninstall`,
        headers: owner.headers,
        payload: {},
      });
      assert.equal(later.statusCode, 200);
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=ANY($1::uuid[])", [made]);
      await app.close();
      await pool.end();
    }
  },
);
