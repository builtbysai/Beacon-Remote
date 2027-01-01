import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { hash } from "@node-rs/argon2";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { FREE_TRIES, createPasswordPace } from "../src/password-pace.js";
import { applyMigrations } from "../src/migrations.js";

test("wrong passwords for one address wait longer each time, up to a cap, and a right one starts over", async () => {
  const waits: number[] = [];
  const pace = createPasswordPace({
    baseMillis: 1000,
    maxMillis: 8000,
    sleep: async (millis) => {
      waits.push(millis);
    },
  });
  for (let attempt = 0; attempt < FREE_TRIES + 5; attempt++)
    (await pace.turn("Someone@Example.test"))!(false);
  assert.deepEqual(waits, [1000, 2000, 4000, 8000, 8000]);
  // The same address in another case is the same address; a right password clears it.
  (await pace.turn("someone@example.test"))!(true);
  waits.length = 0;
  (await pace.turn("someone@example.test"))!(false);
  assert.deepEqual(waits, []);
  // Another address has its own count.
  (await pace.turn("other@example.test"))!(false);
  assert.deepEqual(waits, []);
});

// Many tries at one address from many places must not go at full speed, and must not lock the owner out either.
test(
  "sign-in tries for one address are slowed and taken one at a time, the same with or without an account",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3025,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      { passwordPace: createPasswordPace({ baseMillis: 300, maxMillis: 300 }) },
    );
    await app.ready();
    const id = randomUUID();
    const email = `${id}@example.test`;
    const password = `pace-${randomBytes(12).toString("hex")}`;
    let place = 0;
    // Each try from a different address, as a spread-out guesser would, so the per-address limit is what is seen.
    const login = (address: string, secret: string) =>
      app.inject({
        method: "POST",
        url: "/api/login",
        headers: { origin },
        remoteAddress: `198.51.100.${++place}`,
        payload: { email: address, password: secret },
      });
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
        [id, email, await hash(password)],
      );
      const nobody = `${randomUUID()}@example.test`;
      for (const address of [email, nobody]) {
        for (let attempt = 0; attempt < FREE_TRIES; attempt++)
          assert.equal((await login(address, "wrong-guess")).statusCode, 401);
        // The next try waits; one made meanwhile is turned away rather than stacked up.
        const started = Date.now();
        const slow = login(address, "wrong-guess");
        await new Promise((resolve) => setTimeout(resolve, 50));
        const meanwhile = await login(address, "wrong-guess");
        assert.equal(meanwhile.statusCode, 429);
        assert.equal((await slow).statusCode, 401);
        assert.ok(Date.now() - started >= 250, "the try was not slowed");
      }
      // The owner is never locked out: the right password still works, after the wait, and starts the count over.
      assert.equal((await login(email, password)).statusCode, 200);
      const started = Date.now();
      assert.equal((await login(email, "wrong-guess")).statusCode, 401);
      assert.ok(Date.now() - started < 250, "the count did not start over");
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await pool.end();
    }
  },
);
