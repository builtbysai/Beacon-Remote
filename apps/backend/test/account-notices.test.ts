import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { hash } from "@node-rs/argon2";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import type { Mail } from "../src/mail.js";

const origin = "https://remote.example.test";
const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");

test(
  "changes are emailed to the owner, only the owner can open them, and only the optional ones can be switched off",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const sent: Mail[] = [];
    let broken = false;
    const app = await createApp(
      pool,
      {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3019,
        SESSION_SECRET: randomBytes(32).toString("hex"),
      },
      {
        mailer: {
          send: async (mail) => {
            if (broken) throw new Error("Mail provider refused (503)");
            sent.push(mail);
          },
        },
        leaked: async () => false,
      },
    );
    await app.ready();
    const until = async (count: number) => {
      for (let tries = 0; sent.length < count && tries < 100; tries++)
        await new Promise((done) => setTimeout(done, 20));
      assert.equal(sent.length, count);
      return sent.at(-1)!;
    };
    const [one, two] = [randomUUID(), randomUUID()];
    const password = "a-long-enough-password";
    const call = (
      method: "GET" | "POST",
      path: string,
      cookie = "",
      payload?: object,
    ) =>
      app.inject({
        method,
        url: `/api/${path}`,
        headers: {
          origin,
          cookie,
          "user-agent":
            "Mozilla/5.0 (Windows NT 10.0) Chrome/143.0.0.0 Safari/537.36",
          "x-time-zone": "America/New_York",
        },
        ...(payload ? { payload } : {}),
      });
    const signIn = async (id: string) => {
      const reply = await call("POST", "login", "", {
        email: `${id}@example.test`,
        password,
      });
      assert.equal(reply.statusCode, 200);
      return `remote_session=${reply.cookies[0]!.value}`;
    };
    try {
      for (const id of [one, two])
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash,email_verified) VALUES ($1,$2,$3,true)",
          [id, `${id}@example.test`, await hash(password)],
        );
      const [mine, theirs] = [await signIn(one), await signIn(two)];
      const listed = (await call("GET", "account/sessions", mine)).json();
      assert.equal(listed.sessions[0].browser, "Chrome on Windows");

      // A helper is an optional email; its link shows the change to its owner and to nobody else.
      const add = (email: string) =>
        call("POST", "team", mine, {
          email,
          role: "technician",
          group: null,
        });
      assert.equal((await add(`${two}@example.test`)).statusCode, 200);
      const mail = await until(1);
      assert.equal(mail.to, `${one}@example.test`);
      assert.match(mail.text, new RegExp(`${two}@example.test`));
      assert.match(mail.text, /Chrome on Windows\n.+ E[SD]T/);
      const id = /#notice=([0-9a-f-]{36})/.exec(mail.text)![1]!;
      const opened = await call("GET", `account/notices/${id}`, mine);
      assert.equal(opened.statusCode, 200);
      assert.equal(opened.json().kind, "helper-added");
      assert.equal(
        (await call("GET", `account/notices/${id}`, theirs)).statusCode,
        404,
      );
      assert.equal(
        (await call("GET", `account/notices/${id}`)).statusCode,
        401,
      );
      // The same person again is a change of role, not new access.
      assert.equal((await add(`${two}@example.test`)).statusCode, 200);

      // Switched off, nothing optional goes out; a new password still does, and the page still knows both.
      assert.equal(
        (await call("POST", "account/mail", mine, { optional: false }))
          .statusCode,
        200,
      );
      const machine = randomUUID();
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Studio PC',$3)",
        [machine, one, randomBytes(32)],
      );
      assert.equal(
        (await call("POST", `machines/${machine}/revoke`, mine, {})).statusCode,
        200,
      );
      const recover = async () => {
        const token = randomBytes(32).toString("base64url");
        await pool.query(
          "INSERT INTO account_recoveries(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '5 minutes')",
          [digest(token), one],
        );
        return call("POST", "account/recover", "", { token, password });
      };
      assert.equal((await recover()).statusCode, 200);
      assert.match((await until(2)).subject, /password was changed/);
      const kept = await pool.query<{ kind: string }>(
        "SELECT kind FROM account_notices WHERE account_id=$1 ORDER BY created_at",
        [one],
      );
      assert.deepEqual(
        kept.rows.map((row) => row.kind),
        ["helper-added", "computer-removed", "password-changed"],
      );

      // A provider that is down never turns the change itself into a failure.
      broken = true;
      assert.equal((await recover()).statusCode, 200);
    } finally {
      await new Promise((done) => setTimeout(done, 100));
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [[one, two]]);
      await app.close();
      await pool.end();
    }
  },
);
