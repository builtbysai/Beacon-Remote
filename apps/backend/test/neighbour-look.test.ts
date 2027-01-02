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
  type LookAnswer,
  lookAnsweredMessage,
} from "../../../packages/protocol/src/index.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

// Another of the owner's computers on the same network may be asked whether a gone one still answers there, only
// while its own user allows it; it answers once, in one word.
test(
  "a neighbour looks for a gone computer only when its user allows it, and answers once",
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
    });
    await app.ready();
    const ownerId = randomUUID();
    const strangerId = randomUUID();
    const token = randomBytes(32).toString("base64url");
    const strangerToken = randomBytes(32).toString("base64url");
    const headers = { origin, cookie: `remote_session=${token}` };
    const stranger = { origin, cookie: `remote_session=${strangerToken}` };
    const gone = randomUUID();
    const neighbour = randomUUID();
    const instanceId = randomUUID();
    const keys = generateKeyPairSync("ed25519");
    const signed = (message: string) =>
      sign(null, Buffer.from(message), keys.privateKey).toString("base64");
    const lan = "0123456789abcdef";
    const listed = async () =>
      (await app.inject({ method: "GET", url: "/api/machines", headers }))
        .json()
        .machines.find((one: { id: string }) => one.id === gone);
    const ask = (who = headers) =>
      app.inject({
        method: "POST",
        url: `/api/machines/${gone}/look`,
        headers: who,
        payload: {},
      });
    const latest = async () =>
      (
        await app.inject({
          method: "GET",
          url: `/api/machines/${gone}/look`,
          headers,
        })
      ).json().look;
    const beat = async (looks: boolean) => {
      const timestamp = Date.now();
      const nonce = randomUUID();
      const response = await app.inject({
        method: "POST",
        url: "/api/agent/heartbeat",
        payload: {
          version: 1,
          machineId: neighbour,
          timestamp,
          nonce,
          instanceId,
          network: { macs: ["AA:BB:CC:DD:EE:02"], lan },
          ...(looks ? { looks: true } : {}),
          signature: signed(
            heartbeatMessage(neighbour, timestamp, nonce, instanceId),
          ),
        },
      });
      assert.equal(response.statusCode, 200);
      return response.json().look as { id: string; macs: string[] }[];
    };
    const answer = (
      look: string,
      said: LookAnswer,
      options: { nonce?: string; signature?: string } = {},
    ) => {
      const body = {
        machineId: neighbour,
        timestamp: Date.now(),
        nonce: options.nonce ?? randomUUID(),
        look,
        answer: said,
      };
      return app.inject({
        method: "POST",
        url: "/api/agent/look",
        payload: {
          version: 1,
          ...body,
          signature: options.signature ?? signed(lookAnsweredMessage(body)),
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
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Laptop',$3),($4,$2,'Desk',$5)",
        [
          neighbour,
          ownerId,
          (
            keys.publicKey.export({ format: "der", type: "spki" }) as Buffer
          ).subarray(12),
          gone,
          randomBytes(32),
        ],
      );

      // Without its user's leave, the neighbour is not offered and gets no question.
      assert.deepEqual(await beat(false), []);
      await pool.query(
        `UPDATE machines SET macs=ARRAY['AA:BB:CC:DD:EE:01'],lan_key=$2,last_seen_at=now()-interval '10 minutes',
           public_ip_hash=(SELECT public_ip_hash FROM machines WHERE id=$3) WHERE id=$1`,
        [gone, lan, neighbour],
      );
      assert.equal((await listed()).canLook, false);
      assert.equal((await ask()).statusCode, 409);

      // With it, the owner alone may ask, once in a while.
      await beat(true);
      assert.equal((await listed()).canLook, true);
      assert.equal((await ask(stranger)).statusCode, 404);
      const asked = await ask();
      assert.equal(asked.statusCode, 200);
      assert.equal(asked.json().via, "Laptop");
      assert.equal((await ask()).statusCode, 429);
      assert.deepEqual(
        { ...(await latest()), at: undefined },
        { via: "Laptop", answer: null, at: undefined, late: false },
      );

      // Taken back before it is delivered, nothing reaches it; allowed again, it gets the question once.
      assert.deepEqual(await beat(false), []);
      const [question, ...more] = await beat(true);
      assert.equal(more.length, 0);
      assert.deepEqual(question!.macs, ["AA:BB:CC:DD:EE:01"]);
      assert.deepEqual(await beat(true), []);

      // It answers once, signed, about what it was asked.
      assert.equal((await answer(randomUUID(), "answers")).statusCode, 404);
      assert.equal(
        (
          await answer(question!.id, "answers", {
            signature: signed("something else"),
          })
        ).statusCode,
        401,
      );
      const nonce = randomUUID();
      assert.equal(
        (await answer(question!.id, "answers", { nonce })).statusCode,
        200,
      );
      assert.equal(
        (await answer(question!.id, "silent", { nonce })).statusCode,
        409,
      );
      assert.equal((await answer(question!.id, "silent")).statusCode, 404);
      assert.equal((await latest()).answer, "answers");

      // A question nobody took in time says so, and is not delivered any more.
      await pool.query(
        "UPDATE machine_looks SET created_at=now()-interval '3 minutes' WHERE target_machine_id=$1",
        [gone],
      );
      assert.equal((await ask()).statusCode, 200);
      await pool.query(
        "UPDATE machine_looks SET created_at=now()-interval '3 minutes' WHERE target_machine_id=$1 AND delivered_at IS NULL",
        [gone],
      );
      assert.equal((await latest()).late, true);
      assert.deepEqual(await beat(true), []);

      // A computer that is there, or a phone, is not looked for.
      await pool.query("UPDATE machines SET phone=true WHERE id=$1", [gone]);
      assert.equal((await listed()).canLook, false);
      assert.equal((await ask()).statusCode, 409);
      await pool.query(
        "UPDATE machines SET phone=false,last_seen_at=now() WHERE id=$1",
        [gone],
      );
      assert.equal((await listed()).canLook, false);
      assert.equal((await ask()).statusCode, 409);

      // It goes with the computer.
      await pool.query("DELETE FROM machines WHERE id=$1", [gone]);
      assert.equal(
        (
          await pool.query(
            "SELECT 1 FROM machine_looks WHERE via_machine_id=$1",
            [neighbour],
          )
        ).rowCount,
        0,
      );
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [
        [ownerId, strangerId],
      ]);
      await pool.end();
    }
  },
);
