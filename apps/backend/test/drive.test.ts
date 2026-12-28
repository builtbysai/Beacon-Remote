import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { hash } from "@node-rs/argon2";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { DRIVE_SCOPE } from "../src/drive.js";
import { applyMigrations } from "../src/migrations.js";

test(
  "Google Drive is connected only by the browser that asked, kept sealed, and forgotten when taken back",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const base = {
      DATABASE_URL: url,
      WEB_ORIGIN: origin,
      NODE_ENV: "test" as const,
      HOST: "127.0.0.1",
      PORT: 3019,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      GOOGLE_CLIENT_ID: "remote-client-id",
      GOOGLE_CLIENT_SECRET: "remote-client-secret",
    };
    // Google's side.
    const refresh = `refresh-${randomUUID()}`;
    let scope = DRIVE_SCOPE;
    let answer: (() => Response) | null = null;
    const asked: { path: string; body: URLSearchParams }[] = [];
    const google = (async (to: string, init: RequestInit) => {
      const body = init.body as URLSearchParams;
      asked.push({ path: new URL(to).pathname, body });
      if (to.endsWith("/revoke")) return new Response("{}");
      if (answer) return answer();
      return Response.json({
        access_token: "access",
        expires_in: 3599,
        scope,
        ...(body.get("grant_type") === "authorization_code"
          ? { refresh_token: refresh }
          : {}),
      });
    }) as typeof fetch;
    const app = await createApp(
      pool,
      { ...base, GOOGLE_DRIVE_ENABLED: "true" },
      { drive: google },
    );
    const off = await createApp(pool, base, { drive: google });
    await Promise.all([app.ready(), off.ready()]);
    let remote = 1;
    const call = (
      method: "GET" | "POST",
      path: string,
      cookie = "",
      payload?: object,
      on = app,
      from = origin,
    ) =>
      on.inject({
        method,
        url: `/api/${path}`,
        headers: { origin: from, ...(cookie ? { cookie } : {}) },
        remoteAddress: `198.18.3.${remote++}`,
        ...(method === "POST" ? { payload: payload ?? {} } : {}),
      });
    const accounts: string[] = [];
    const password = randomBytes(24).toString("base64url");
    const person = async () => {
      const id = randomUUID();
      accounts.push(id);
      const email = `${id}@example.test`;
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,$3)",
        [id, email, await hash(password)],
      );
      const login = await call("POST", "login", "", { email, password });
      return {
        id,
        cookie: String(login.headers["set-cookie"]).split(";")[0]!,
      };
    };
    const connect = async (cookie: string, query = "&code=one") => {
      const start = await call("POST", "drive/connect", cookie);
      assert.equal(start.statusCode, 200);
      const to = new URL(start.json().url);
      const mine = `${start.cookies[0]!.name}=${start.cookies[0]!.value}`;
      const back = `drive/callback?state=${to.searchParams.get("state")}${query}`;
      return { to, mine, back };
    };
    const kept = async (id: string) =>
      (
        await pool.query<{ refresh_token: Buffer }>(
          "SELECT refresh_token FROM drive_connections WHERE account_id=$1",
          [id],
        )
      ).rows[0]?.refresh_token;
    try {
      const one = await person();
      assert.equal((await call("GET", "drive")).statusCode, 401);
      assert.deepEqual((await call("GET", "drive", one.cookie)).json(), {
        available: true,
        connected: false,
        waiting: false,
      });
      // Not switched on: nothing is offered and nothing starts.
      assert.equal(
        (await call("GET", "drive", one.cookie, undefined, off)).json()
          .available,
        false,
      );
      assert.equal(
        (await call("POST", "drive/connect", one.cookie, {}, off)).statusCode,
        404,
      );
      assert.equal(
        (
          await call(
            "POST",
            "drive/connect",
            one.cookie,
            {},
            app,
            "https://elsewhere.test",
          )
        ).statusCode,
        403,
      );

      // Asks for this one permission and nothing about the person.
      const first = await connect(one.cookie);
      assert.equal(first.to.searchParams.get("scope"), DRIVE_SCOPE);
      assert.equal(first.to.searchParams.get("access_type"), "offline");
      assert.equal(
        (await call("GET", "drive", one.cookie)).json().waiting,
        true,
      );
      // Another browser cannot finish it, nor one with another state.
      await call("GET", first.back);
      await call(
        "GET",
        `drive/callback?state=${"a".repeat(43)}&code=one`,
        first.mine,
      );
      assert.equal(asked.length, 0);
      assert.equal(await kept(one.id), undefined);
      await call("GET", first.back, first.mine);
      const stored = await kept(one.id);
      assert.ok(stored && !stored.includes(refresh));
      assert.deepEqual((await call("GET", "drive", one.cookie)).json(), {
        available: true,
        connected: true,
        waiting: false,
      });
      // The same answer a second time does nothing.
      const before = asked.length;
      await call("GET", first.back, first.mine);
      assert.equal(asked.length, before);

      // Tokens: only for the account that connected.
      const two = await person();
      assert.equal((await call("POST", "drive/token")).statusCode, 401);
      assert.equal(
        (await call("POST", "drive/token", two.cookie)).statusCode,
        409,
      );
      const token = await call("POST", "drive/token", one.cookie);
      assert.deepEqual(token.json(), {
        token: "access",
        expiresInSeconds: 3599,
      });
      assert.equal(asked.at(-1)!.body.get("refresh_token"), refresh);
      // Trouble at Google keeps the permission; one taken back there is forgotten.
      answer = () => new Response("", { status: 500 });
      assert.equal(
        (await call("POST", "drive/token", one.cookie)).statusCode,
        503,
      );
      assert.ok(await kept(one.id));
      answer = () => Response.json({ error: "invalid_grant" }, { status: 400 });
      assert.equal(
        (await call("POST", "drive/token", one.cookie)).statusCode,
        409,
      );
      assert.equal(await kept(one.id), undefined);
      answer = null;

      // Cancelled at Google, or its box left unticked: not connected, and what was given is given back.
      const cancelled = await connect(two.cookie, "&error=access_denied");
      await call("GET", cancelled.back, cancelled.mine);
      assert.deepEqual((await call("GET", "drive", two.cookie)).json(), {
        available: true,
        connected: false,
        waiting: false,
      });
      scope = "openid";
      const unticked = await connect(two.cookie);
      await call("GET", unticked.back, unticked.mine);
      assert.equal(await kept(two.id), undefined);
      assert.equal(asked.at(-1)!.path, "/revoke");
      scope = DRIVE_SCOPE;

      // Disconnect, and deleting the account, take it back at Google too.
      for (const end of ["drive/disconnect", "account/delete"]) {
        const again = await connect(two.cookie);
        await call("GET", again.back, again.mine);
        assert.ok(await kept(two.id));
        const done = await call(
          "POST",
          end,
          two.cookie,
          end === "account/delete" ? { password, confirm: "DELETE" } : {},
        );
        assert.equal(done.statusCode, 200);
        assert.equal(await kept(two.id), undefined);
        assert.equal(asked.at(-1)!.path, "/revoke");
        assert.equal(asked.at(-1)!.body.get("token"), refresh);
      }
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=ANY($1)", [accounts]);
      await Promise.all([app.close(), off.close()]);
      await pool.end();
    }
  },
);
