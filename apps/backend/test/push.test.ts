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
import { createPush, pushMessage, readPushKey } from "../src/push.js";

test("a broken push key file is refused without showing it", () => {
  const secret = Buffer.from('{"private_key":"do-not-show"}').toString(
    "base64",
  );
  assert.throws(
    () => readPushKey(secret),
    (error: Error) => !String(error).includes("do-not-show"),
  );
});

test(
  "only the phone itself registers for push, and a push says nothing about who asks",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const google = generateKeyPairSync("rsa", {
      modulusLength: 2048,
      privateKeyEncoding: { type: "pkcs8", format: "pem" },
      publicKeyEncoding: { type: "spki", format: "pem" },
    });
    const sent: string[] = [];
    let answer = 200;
    const answers: (number | "down")[] = [];
    const pauses: number[] = [];
    const failures: string[] = [];
    const push = createPush(
      pool,
      {
        type: "service_account",
        project_id: "test-project",
        client_email: "push@test-project.example.test",
        private_key: google.privateKey,
      },
      (reason) => failures.push(reason),
      (async (address: string, init: RequestInit) => {
        if (address.includes("oauth2"))
          return Response.json({ access_token: "a", expires_in: 3600 });
        sent.push(String(init.body));
        const next = answers.shift() ?? answer;
        if (next === "down") throw new TypeError("fetch failed");
        return Response.json(
          {},
          {
            status: next,
            headers: next === 429 ? { "retry-after": "60" } : {},
          },
        );
      }) as typeof fetch,
      async (millis) => void pauses.push(millis),
    );
    const origin = "https://remote.example.test";
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3023,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      { push },
    );
    const account = randomUUID();
    const cookie = randomBytes(32).toString("base64url");
    const phone = (name: string) => ({
      id: randomUUID(),
      name,
      keys: generateKeyPairSync("ed25519"),
    });
    const [first, second] = [phone("Private name"), phone("Second")];
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x')",
        [account, `${account}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
        [createHash("sha256").update(cookie).digest("hex"), account],
      );
      for (const each of [first, second])
        await pool.query(
          "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,$3,$4,now()-interval '10 minutes')",
          [
            each.id,
            account,
            each.name,
            each.keys.publicKey
              .export({ type: "spki", format: "der" })
              .subarray(-32),
          ],
        );
      const register = (
        who: typeof first,
        token: string | null,
        signer = who,
        nonce: string = randomUUID(),
      ) => {
        const timestamp = Date.now();
        return app.inject({
          method: "POST",
          url: "/api/agent/push",
          payload: {
            version: 1,
            machineId: who.id,
            timestamp,
            nonce,
            token,
            signature: sign(
              null,
              Buffer.from(pushMessage(who.id, timestamp, nonce, token)),
              signer.keys.privateKey,
            ).toString("base64url"),
          },
        });
      };
      const addresses = async () =>
        (
          await pool.query<{ machine_id: string; token: string }>(
            "SELECT machine_id,token FROM push_registrations WHERE machine_id=ANY($1)",
            [[first.id, second.id]],
          )
        ).rows;
      const wake = () =>
        app.inject({
          method: "POST",
          url: `/api/machines/${first.id}/wake`,
          headers: { origin, cookie: `remote_session=${cookie}` },
          payload: {},
        });
      const canWake = async () =>
        (
          await app.inject({
            url: "/api/machines",
            headers: { cookie: `remote_session=${cookie}` },
          })
        )
          .json()
          .machines.find((m: { id: string }) => m.id === first.id).canWake;
      const token = `tok:${randomBytes(20).toString("hex")}`;

      assert.equal((await register(first, token, second)).statusCode, 401);
      assert.equal(await canWake(), false);
      const nonce = randomUUID();
      assert.equal(
        (await register(first, token, first, nonce)).statusCode,
        200,
      );
      assert.equal((await register(first, null, first, nonce)).statusCode, 409);
      assert.equal(await canWake(), true);

      const woken = await wake();
      assert.deepEqual(woken.json(), { ok: true, via: null });
      assert.equal(sent.length, 1);
      const message = JSON.parse(sent[0]!).message;
      assert.deepEqual(message.data, { v: "1" });
      assert.equal(message.notification, undefined);
      for (const secret of [first.id, first.name, account])
        assert.ok(!sent[0]!.includes(secret));

      // Google busy, or the network down: tried again, and only then given up. The address stays.
      answers.push(503, "down");
      assert.equal(await push.wake(first.id), true);
      assert.equal(sent.length, 4);
      assert.deepEqual(pauses, [1000, 3000]);
      answers.push(500, 500, 500);
      assert.equal(await push.wake(first.id), false);
      assert.equal(sent.length, 7);
      // Told to stay away for a minute: no second try.
      answers.push(429);
      assert.equal(await push.wake(first.id), false);
      assert.equal(sent.length, 8);
      assert.equal((await addresses()).length, 1);
      // Two requests at once ring once.
      assert.deepEqual(
        await Promise.all([push.wake(first.id), push.wake(first.id)]),
        [true, true],
      );
      assert.equal(sent.length, 9);
      sent.length = 0;

      // Paired again: the address follows the newest pairing, so the old one can no longer ring this phone.
      assert.equal((await register(second, token)).statusCode, 200);
      assert.deepEqual(await addresses(), [{ machine_id: second.id, token }]);
      assert.equal(await push.wake(first.id), false);

      // Google says the app is gone: the address goes too, and the person is told it did not work.
      assert.equal((await register(first, `${token}x`)).statusCode, 200);
      answer = 404;
      assert.equal((await wake()).statusCode, 409);
      assert.deepEqual(await addresses(), [{ machine_id: second.id, token }]);
      assert.ok(!failures.join().includes(token));

      // "Go offline" on the phone, and a removed phone, are both out of reach.
      answer = 200;
      assert.equal((await register(first, `${token}y`)).statusCode, 200);
      await pool.query("UPDATE machines SET revoked_at=now() WHERE id=$1", [
        first.id,
      ]);
      assert.equal(await push.wake(first.id), false);
      assert.equal((await register(second, null)).statusCode, 200);
      assert.equal(await push.wake(second.id), false);
      assert.equal(sent.length, 1);
    } finally {
      await app.close();
      await pool.query("DELETE FROM machines WHERE account_id=$1", [account]);
      await pool.query("DELETE FROM accounts WHERE id=$1", [account]);
      await pool.end();
    }
  },
);
