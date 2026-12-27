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
import { heartbeatMessage } from "../../../packages/protocol/src/index.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

test(
  "a restart is offered only for a computer trusted with control, delivered once to its own heartbeat",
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
        [sha(token), id],
      );
      return { id, headers: { origin, cookie: `remote_session=${token}` } };
    };
    const owner = await person();
    const stranger = await person();
    const keys = generateKeyPairSync("ed25519");
    const machine = randomUUID();
    let instanceId = randomUUID();
    const beat = async () => {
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
          signature: sign(
            null,
            Buffer.from(
              heartbeatMessage(machine, timestamp, nonce, instanceId),
            ),
            keys.privateKey,
          ).toString("base64"),
        },
      });
      assert.equal(response.statusCode, 200);
      return response.json();
    };
    const restart = (who: typeof owner) =>
      app.inject({
        method: "POST",
        url: `/api/machines/${machine}/restart`,
        headers: who.headers,
        payload: {},
      });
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
      // Attended (the default) is never enough.
      assert.equal((await restart(owner)).statusCode, 409);
      await pool.query(
        "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',false)",
        [machine],
      );
      assert.equal((await restart(owner)).statusCode, 409, "trusted view only");
      await pool.query(
        "UPDATE machine_access SET allow_control=true WHERE machine_id=$1",
        [machine],
      );
      assert.equal((await restart(stranger)).statusCode, 409);
      const requested = await restart(owner);
      assert.equal(requested.statusCode, 200);
      assert.equal(requested.json().hostInstanceId, instanceId);
      assert.equal((await restart(owner)).statusCode, 429);
      // Delivered once, to the computer's own heartbeat.
      const told = await beat();
      assert.equal(typeof told.restart.id, "string");
      assert.equal((await beat()).restart, null);
      const timestamp = Date.now(),
        nonce = randomUUID();
      const signature = sign(
        null,
        Buffer.from(heartbeatMessage(machine, timestamp, nonce, instanceId)),
        keys.privateKey,
      ).toString("base64");
      for (const altered of [randomUUID(), undefined]) {
        assert.equal(
          (
            await app.inject({
              method: "POST",
              url: "/api/agent/heartbeat",
              payload: {
                version: 1,
                machineId: machine,
                timestamp,
                nonce,
                instanceId: altered,
                signature,
              },
            })
          ).statusCode,
          401,
          "the host instance cannot be substituted or stripped",
        );
      }
      instanceId = randomUUID();
      await beat();
      const inventory = (
        await app.inject({
          method: "GET",
          url: "/api/machines",
          headers: owner.headers,
        })
      ).json().machines;
      assert.equal(inventory[0].online, true);
      assert.equal(
        inventory[0].hostInstanceId,
        instanceId,
        "a fast host restart is visible without waiting for presence expiry",
      );
      // An offline computer cannot be asked.
      await pool.query(
        "UPDATE machines SET last_seen_at=now()-interval '5 minutes' WHERE id=$1",
        [machine],
      );
      await pool.query("DELETE FROM machine_restarts WHERE machine_id=$1", [
        machine,
      ]);
      assert.equal((await restart(owner)).statusCode, 409);

      // Someone the computer is shared with (ADR 0083): only if the owner allowed it, and only from their own open,
      // driving control connection.
      await beat();
      const share = (extra: object) =>
        app.inject({
          method: "POST",
          url: `/api/machines/${machine}/relationships`,
          headers: owner.headers,
          payload: {
            email: `${stranger.id}@example.test`,
            days: 1,
            ...extra,
          },
        });
      const connected = async (relationship: string, capability: string) => {
        const id = randomUUID();
        await pool.query(
          `INSERT INTO view_sessions(id,account_id,machine_id,source,token_hash,expires_at,status,capability,relationship_id)
           VALUES ($1,$2,$3,'desktop',$4,now()+interval '1 hour','active',$5,$6)`,
          [id, stranger.id, machine, sha(id), capability, relationship],
        );
        return id;
      };
      const restartFrom = async (who: typeof owner, session: string) =>
        (
          await app.inject({
            method: "POST",
            url: `/api/sessions/${session}/restart`,
            headers: who.headers,
            payload: {},
          })
        ).statusCode;
      const control = "desktop:control";
      const granted = async (extra: object) => {
        const response = await share(extra);
        assert.equal(response.statusCode, 200);
        return response.json().id as string;
      };
      const unsaid = await connected(
        await granted({ capability: control }),
        control,
      );
      assert.equal(await restartFrom(stranger, unsaid), 403, "off by default");
      const viewer = await granted({
        capability: "desktop:view",
        mayRestart: true,
      });
      assert.equal(
        (
          await pool.query(
            "SELECT may_restart FROM support_relationships WHERE id=$1",
            [viewer],
          )
        ).rows[0].may_restart,
        false,
        "someone who only watches is never allowed to",
      );
      const relationship = await granted({
        capability: control,
        mayRestart: true,
      });
      assert.equal(
        await restartFrom(stranger, unsaid),
        403,
        "a connection of an earlier share gives nothing",
      );
      const watching = await connected(relationship, "desktop:view");
      assert.equal(await restartFrom(stranger, watching), 403);
      const session = await connected(relationship, control);
      assert.equal(await restartFrom(owner, session), 403, "not their own");
      for (const [column, off, on] of [
        ["driving", "false", "true"],
        ["status", "'ended'", "'active'"],
      ]) {
        await pool.query(
          `UPDATE view_sessions SET ${column}=${off} WHERE id=$1`,
          [session],
        );
        assert.equal(await restartFrom(stranger, session), 403, column);
        await pool.query(
          `UPDATE view_sessions SET ${column}=${on} WHERE id=$1`,
          [session],
        );
      }
      await pool.query(
        "UPDATE machine_access SET mode='attended',allow_control=false WHERE machine_id=$1",
        [machine],
      );
      assert.equal(await restartFrom(stranger, session), 409, "attended");
      await pool.query(
        "UPDATE machine_access SET mode='trusted',allow_control=true WHERE machine_id=$1",
        [machine],
      );
      assert.equal(await restartFrom(stranger, session), 200);
      assert.equal((await beat()).restart.byHelper, true);
      const recorded = await pool.query(
        "SELECT account_id,actor_account_id FROM audit_events WHERE machine_id=$1 AND action='machine.restart.requested' ORDER BY occurred_at DESC LIMIT 1",
        [machine],
      );
      assert.deepEqual(recorded.rows[0], {
        account_id: owner.id,
        actor_account_id: stranger.id,
      });
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=ANY($1::uuid[])", [made]);
      await app.close();
      await pool.end();
    }
  },
);
