import assert from "node:assert/strict";
import {
  createHash,
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
  type KeyObject,
} from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import {
  approvalBytes,
  hostViewersMessage,
  signinViewersMessage,
} from "../../../packages/protocol/src/index.js";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";

type KeyPair = { publicKey: KeyObject; privateKey: KeyObject };

test(
  "approvals are carried only for the account that made them, and a removed browser is out everywhere",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    assert.equal(new URL(url).hostname, "127.0.0.1");
    const admin = new Pool({ connectionString: url });
    const schema = `browsers_${randomUUID().replaceAll("-", "")}`;
    await admin.query(`CREATE SCHEMA ${schema}`);
    const pool = new Pool({
      connectionString: url,
      options: `-c search_path=${schema}`,
    });
    const origin = "https://remote.example.test";
    const pair = () => generateKeyPairSync("ed25519");
    const raw = (key: KeyPair) =>
      key.publicKey.export({ format: "der", type: "spki" }).subarray(-32);
    const text = (key: KeyPair) => raw(key).toString("base64url");
    const [machineKey, endpoint, first, second, foreign] = [
      pair(),
      pair(),
      pair(),
      pair(),
      pair(),
    ];
    const [machine, account, other] = [
      randomUUID(),
      randomUUID(),
      randomUUID(),
    ];
    const tokens = Array.from({ length: 3 }, () =>
      randomBytes(32).toString("base64url"),
    );
    const as = (at: number) => ({
      origin,
      cookie: `remote_session=${tokens[at]}`,
    });
    let app: Awaited<ReturnType<typeof createApp>> | undefined;
    const call = (
      method: "GET" | "POST" | "PUT" | "DELETE",
      path: string,
      headers?: Record<string, string>,
      payload?: object,
    ) => app!.inject({ method, url: path, headers, payload });
    const approval = (by: KeyPair, whom: KeyPair, computer = endpoint) => {
      const issuedAtMs = Date.now();
      return {
        machineId: machine,
        viewerKey: text(whom),
        approverKey: text(by),
        issuedAtMs,
        signature: sign(
          null,
          approvalBytes({
            endpointKey: text(computer),
            viewerKey: text(whom),
            issuedAtMs,
          }),
          by.privateKey,
        ).toString("base64url"),
      };
    };
    const base = () => ({
      version: 1 as const,
      machineId: machine,
      timestamp: Date.now(),
      nonce: randomUUID(),
      signature: "",
    });
    const service = (
      approved: string[],
      signer = endpoint,
      people?: string[],
    ) => {
      const body = { ...base(), approved, ...(people && { people }) };
      body.signature = sign(
        null,
        Buffer.from(signinViewersMessage(body)),
        signer.privateKey,
      ).toString("base64");
      return body;
    };
    try {
      await applyMigrations(pool);
      await applyMigrations(pool);
      for (const id of [account, other])
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
          [id, `${id}@example.test`],
        );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Fixture',$3)",
        [machine, account, raw(machineKey)],
      );
      await pool.query(
        `INSERT INTO signin_endpoints(machine_id,public_key,enabled,binding_timestamp,binding_nonce,binding_signature)
         VALUES ($1,$2,true,1,$3,'fixture')`,
        [machine, raw(endpoint), randomUUID()],
      );
      for (const [at, id] of [account, account, other].entries())
        await pool.query(
          "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
          [createHash("sha256").update(tokens[at]!).digest("hex"), id],
        );
      app = await createApp(pool, {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3010,
        SESSION_SECRET: randomBytes(32).toString("hex"),
        CONTROL_ENABLED: "true",
        SIGNIN_AUTHORITY_ENABLED: "true",
        SIGNIN_MEDIA_ENABLED: "true",
        PERSON_ADMINISTRATOR_ENABLED: "true",
      });
      const add = (at: number, key: KeyPair) =>
        call("PUT", "/api/browsers/this", as(at), {
          viewerKey: text(key),
          label: `Browser ${at}`,
        });
      assert.equal(
        (
          await call(
            "PUT",
            "/api/browsers/this",
            { ...as(0), origin: "https://elsewhere.example.test" },
            { viewerKey: text(first), label: "x" },
          )
        ).statusCode,
        403,
      );
      for (const [at, key] of [first, second, foreign].entries())
        assert.equal((await add(at, key)).statusCode, 200);

      const approve = (at: number, body: object) =>
        call("POST", "/api/browsers/approvals", as(at), { approvals: [body] });
      // Not signed by the named browser, not its own account's browser or computer, for another service, or by itself.
      for (const [at, body] of [
        [0, { ...approval(second, second), approverKey: text(first) }],
        [0, approval(first, foreign)],
        [2, approval(foreign, foreign)],
        [2, approval(first, second)],
        [0, approval(first, second, pair())],
        [0, approval(first, first)],
      ] as const)
        assert.equal((await approve(at, body)).statusCode, 400);
      assert.equal((await approve(0, approval(first, second))).statusCode, 200);

      // Only the service itself is told, and only once for each question.
      const post = (body: object) =>
        call("POST", "/api/signin/viewers", {}, body);
      assert.equal((await post(service([], machineKey))).statusCode, 401);
      const question = service([text(first)]);
      const told = await post(question);
      assert.equal(told.statusCode, 200);
      assert.deepEqual(
        told
          .json()
          .approvals.map((one: { viewerKey: string; approverKey: string }) => [
            one.viewerKey,
            one.approverKey,
          ]),
        [[text(second), text(first)]],
      );
      assert.deepEqual(told.json().removed, []);
      assert.equal((await post(question)).statusCode, 409);
      const listed = (await call("GET", "/api/browsers", as(0))).json();
      assert.equal(listed.browsers.length, 2);
      assert.deepEqual(listed.machines[0].approved, [text(first)]);
      assert.equal(
        (await call("GET", "/api/browsers", as(2))).json().machines.length,
        0,
      );

      const host = base();
      host.signature = sign(
        null,
        Buffer.from(hostViewersMessage(host)),
        machineKey.privateKey,
      ).toString("base64");
      const offered = await call("POST", "/api/agent/browsers", {}, host);
      assert.deepEqual(
        offered
          .json()
          .browsers.map(
            (one: { viewerKey: string; approved: boolean }) =>
              `${one.viewerKey} ${one.approved}`,
          )
          .sort(),
        [`${text(first)} true`, `${text(second)} false`].sort(),
      );

      // ADR 0097: somebody else's browser is offered to the computer only while the owner allows them there.
      const offeredPeople = async () => {
        const body = base();
        body.signature = sign(
          null,
          Buffer.from(hostViewersMessage(body)),
          machineKey.privateKey,
        ).toString("base64");
        return (await call("POST", "/api/agent/browsers", {}, body)).json()
          .people as { viewerKey: string; label: string; approved: boolean }[];
      };
      const reported = async (people: string[]) =>
        (await post(service([text(first)], endpoint, people))).json()
          .peopleRemoved;
      assert.deepEqual(await offeredPeople(), []);
      assert.deepEqual(await reported([text(foreign)]), [text(foreign)]);
      await pool.query(
        `INSERT INTO support_relationships(id,machine_id,helper_account_id,capability,expires_at,may_admin)
         VALUES ($1,$2,$3,'desktop:control',now()+interval '1 day',true)`,
        [randomUUID(), machine, other],
      );
      assert.deepEqual(await reported([text(foreign), text(first)]), [
        text(first),
      ]);
      assert.deepEqual(await offeredPeople(), [
        {
          viewerKey: text(foreign),
          label: `${other}@example.test · Browser 2`,
          approved: true,
        },
      ]);
      // The list is part of what the computer signs.
      const altered = service([text(first)], endpoint, []);
      altered.people = [text(foreign)];
      assert.equal((await post(altered)).statusCode, 401);
      for (const end of [
        "may_admin=false",
        "may_admin=true,tools='{files}'",
        "tools=NULL,expires_at=now()",
        "expires_at=now()+interval '1 day',revoked_at=now()",
      ]) {
        await pool.query(
          `UPDATE support_relationships SET ${end} WHERE machine_id=$1`,
          [machine],
        );
        assert.deepEqual(await reported([text(foreign)]), [text(foreign)], end);
        assert.deepEqual(await offeredPeople(), [], end);
      }

      // Removed: signed out, listed for the computer to drop, its approvals gone, and its key never taken again.
      const id = listed.browsers.find(
        (one: { viewerKey: string }) => one.viewerKey === text(second),
      ).id;
      assert.equal(
        (await call("DELETE", `/api/browsers/${id}`, as(2))).statusCode,
        404,
      );
      assert.equal(
        (await call("DELETE", `/api/browsers/${id}`, as(0))).statusCode,
        200,
      );
      assert.equal((await call("GET", "/api/browsers", as(1))).statusCode, 401);
      const after = (await post(service([text(first), text(second)]))).json();
      assert.deepEqual(after, { approvals: [], removed: [text(second)] });
      assert.equal((await add(0, second)).statusCode, 410);
      assert.equal((await approve(0, approval(first, second))).statusCode, 400);
      // A removed browser that kept its key is not named to the computer when it asks for a session.
      await pool.query("UPDATE machines SET last_seen_at=now() WHERE id=$1", [
        machine,
      ]);
      const asked = await call(
        "POST",
        `/api/machines/${machine}/sessions`,
        as(0),
        {
          source: "synthetic",
          viewerKey: text(second),
        },
      );
      assert.equal(asked.statusCode, 200, asked.body);
      assert.equal(
        (
          await pool.query("SELECT viewer_key FROM view_sessions WHERE id=$1", [
            asked.json().id,
          ])
        ).rows[0].viewer_key,
        null,
      );

      // Another new browser: the owner is told once that it waits. The first ones had nobody to be approved by.
      const third = pair();
      assert.equal((await add(0, third)).statusCode, 200);
      assert.equal((await add(0, third)).statusCode, 200);
      let waiting: string[][] = [];
      for (let tries = 0; tries < 50 && !waiting.length; tries++) {
        await new Promise((resolve) => setTimeout(resolve, 20));
        waiting = (
          await pool.query<{ detail: string[] }>(
            "SELECT detail FROM account_notices WHERE account_id=$1 AND kind='browser-waiting'",
            [account],
          )
        ).rows.map((row) => row.detail);
      }
      assert.deepEqual(waiting, [["Browser 0"]]);
      // The last one used comes first.
      assert.equal(
        (await call("GET", "/api/browsers", as(0))).json().browsers[0]
          .viewerKey,
        text(third),
      );
    } finally {
      await app?.close();
      await pool.end();
      await admin.query(`DROP SCHEMA ${schema} CASCADE`);
      await admin.end();
    }
  },
);
