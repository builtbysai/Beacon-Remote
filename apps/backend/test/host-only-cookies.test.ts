import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { hash } from "@node-rs/argon2";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";

// In production the browser takes the session only as a __Host- cookie: from this host, over HTTPS, for the whole
// site. A cookie of the plain name, which another host under the same domain could set, is ignored.
test(
  "a production session lives only in a __Host- cookie",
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
      NODE_ENV: "production",
      HOST: "127.0.0.1",
      PORT: 3025,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      REMOVAL_SIGNING_KEY: randomBytes(32).toString("hex"),
    });
    await app.ready();
    const id = randomUUID();
    const email = `${id}@example.test`;
    const password = randomBytes(24).toString("base64url");
    const machines = (cookie: string) =>
      app.inject({ method: "GET", url: "/api/machines", headers: { cookie } });
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
        [id, email, await hash(password)],
      );
      const signedIn = await app.inject({
        method: "POST",
        url: "/api/login",
        headers: { origin },
        remoteAddress: "198.18.4.1",
        payload: { email, password },
      });
      assert.equal(signedIn.statusCode, 200);
      const set = String(signedIn.headers["set-cookie"]);
      assert.match(set, /^__Host-remote_session=/);
      assert.match(set, /Path=\//);
      assert.match(set, /Secure/);
      assert.doesNotMatch(set, /Domain=/);
      const token = /^__Host-remote_session=([^;]+)/.exec(set)![1]!;
      assert.equal(
        (await machines(`__Host-remote_session=${token}`)).statusCode,
        200,
      );
      // The same token under the plain name is not taken, alone or beside the real one.
      assert.equal((await machines(`remote_session=${token}`)).statusCode, 401);
      const other = randomBytes(32).toString("base64url");
      assert.equal(
        (
          await machines(
            `remote_session=${other}; __Host-remote_session=${token}`,
          )
        ).statusCode,
        200,
      );
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await pool.end();
    }
  },
);
