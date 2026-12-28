import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import { hash } from "@node-rs/argon2";

test(
  "connections stay in the history, one browser can be signed out, and the password is changed with the old one",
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
      PORT: 3010,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true",
      TURN_URLS: ["turn:relay.example.test:3478"],
      TURN_SECRET: randomBytes(32).toString("hex"),
    });
    const account = randomUUID(),
      machine = randomUUID();
    const tokens = [0, 1, 2].map(() => randomBytes(32).toString("base64url"));
    const digest = (token: string) =>
      createHash("sha256").update(token).digest("hex");
    const headers = {
      origin: "https://remote.example.test",
      cookie: `remote_session=${tokens[0]}`,
    };
    const post = (path: string, payload: object) =>
      app.inject({ method: "POST", url: `/api/${path}`, headers, payload });
    const history = async () =>
      (
        await app.inject({ method: "GET", url: "/api/sessions", headers })
      ).json<{
        sessions: {
          machineName: string;
          status: string;
          createdAt: string;
          endedAt: string | null;
        }[];
      }>().sessions;
    const lease = async (token: string) => {
      const id = randomUUID();
      await pool.query(
        `INSERT INTO signin_leases(id,machine_id,account_id,browser_token_hash,endpoint_version,policy_version,instance_id,console_session_id,expires_at)
         VALUES ($1,$2,$3,$4,1,1,$5,1,now()+interval '15 seconds')`,
        [id, machine, account, digest(token), randomUUID()],
      );
      return id;
    };
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
        [account, `${account}@example.test`, await hash("the old password")],
      );
      for (const token of tokens)
        await pool.query(
          "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '8 hours')",
          [digest(token), account],
        );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Desk',$3)",
        [machine, account, randomBytes(32)],
      );

      const first = await lease(tokens[1]!);
      assert.deepEqual(
        (await history()).map(({ status }) => status),
        ["active"],
      );
      await pool.query("UPDATE signin_leases SET ended_at=now() WHERE id=$1", [
        first,
      ]);
      // A reconnect right after is the same connection.
      await lease(tokens[1]!);
      assert.equal((await history()).length, 1);

      // Signing that browser out takes its authority, not the record.
      const browsers = (
        await app.inject({
          method: "GET",
          url: "/api/account/sessions",
          headers,
        })
      ).json<{ sessions: { id: string }[] }>().sessions;
      assert.equal(browsers.length, 3);
      const id = digest(tokens[1]!).slice(0, 16);
      assert.equal(
        (await post("account/sessions/end", { id })).statusCode,
        200,
      );
      assert.equal(
        (
          await post("account/sessions/end", {
            id: digest(tokens[0]!).slice(0, 16),
          })
        ).statusCode,
        404,
      );
      assert.equal(
        (await pool.query("SELECT 1 FROM signin_leases")).rowCount,
        0,
      );
      const [kept] = await history();
      assert.equal(kept?.status, "ended");
      assert.ok(kept?.endedAt);

      const next = "a new and longer password";
      assert.equal(
        (await post("account/password", { password: "wrong one", next }))
          .statusCode,
        401,
      );
      assert.equal(
        (await post("account/password", { password: "the old password", next }))
          .statusCode,
        200,
      );
      assert.equal(
        (
          await pool.query(
            "SELECT 1 FROM browser_sessions WHERE account_id=$1",
            [account],
          )
        ).rowCount,
        1,
      );
      assert.equal(
        (
          await post("login", {
            email: `${account}@example.test`,
            password: next,
          })
        ).statusCode,
        200,
      );
    } finally {
      await app.close();
      await pool.query("DELETE FROM accounts WHERE id=$1", [account]);
      await pool.end();
    }
  },
);
