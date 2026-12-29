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
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";
import {
  alertsMessage,
  alertsWait,
  promptPhones,
} from "../src/phone-alerts.js";
import { signinPromptMessage } from "../../../packages/protocol/src/index.js";

test(
  "a Windows prompt shows on its owner's phone and bell once, and goes from both when it is answered or gone",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    assert.equal(new URL(url).hostname, "127.0.0.1");
    const admin = new Pool({ connectionString: url });
    const schema = `prompts_${randomUUID().replaceAll("-", "")}`;
    await admin.query(`CREATE SCHEMA ${schema}`);
    const pool = new Pool({
      connectionString: url,
      options: `-c search_path=${schema}`,
    });
    const knocks: boolean[] = [];
    const push = {
      wake: async () => true,
      alert: async (_: string, urgent: boolean) => {
        knocks.push(urgent);
        return true;
      },
    };
    const origin = "https://remote.example.test";
    let app: Awaited<ReturnType<typeof createApp>> | undefined;
    const [endpoint, phone, outsider, app_] = [1, 2, 3, 4].map(() =>
      generateKeyPairSync("ed25519"),
    ) as [Keys, Keys, Keys, Keys];
    type Keys = { publicKey: KeyObject; privateKey: KeyObject };
    const raw = (key: Keys) =>
      key.publicKey.export({ format: "der", type: "spki" }).subarray(-32);
    const [account, other, computer, handset] = [1, 2, 3, 4].map(() =>
      randomUUID(),
    ) as [string, string, string, string];
    const tokens = { [account]: "", [other]: "" };
    // The phones are told after the computer has its answer, so a test waits for it.
    const knocked = async (...expected: boolean[]) => {
      for (let waited = 0; waited < 3000; waited += 20) {
        if (knocks.length >= expected.length) break;
        await new Promise((done) => setTimeout(done, 20));
      }
      assert.deepEqual(knocks, expected);
    };
    const settle = () => new Promise((done) => setTimeout(done, 100));
    const report = async (
      prompt: { id: string; program: string; publisher: string } | null,
      signer = endpoint,
      nonce: string = randomUUID(),
    ) => {
      const body = {
        version: 1 as const,
        machineId: computer,
        timestamp: Date.now(),
        nonce,
        prompt,
        signature: "",
      };
      body.signature = sign(
        null,
        Buffer.from(signinPromptMessage(body)),
        signer.privateKey,
      ).toString("base64");
      const answer = await app!.inject({
        method: "POST",
        url: "/api/signin/prompt",
        payload: body,
      });
      await settle();
      return answer.statusCode;
    };
    const onPhone = async () => {
      const timestamp = Date.now();
      const nonce = randomUUID();
      const answer = await app!.inject({
        method: "POST",
        url: "/api/agent/alerts",
        payload: {
          version: 1,
          machineId: handset,
          timestamp,
          nonce,
          shown: [],
          signature: sign(
            null,
            Buffer.from(alertsMessage(handset, timestamp, nonce, [])),
            phone.privateKey,
          ).toString("base64url"),
        },
      });
      return answer.json().prompts as { id: string; program: string }[];
    };
    const bell = async (who = account) =>
      (
        await app!.inject({
          url: "/api/notifications",
          headers: { cookie: `remote_session=${tokens[who]}` },
        })
      ).json().prompts as { id: string; name: string; publisher: string }[];
    const ask = (id = randomUUID()) => ({
      id,
      program: "Setup",
      publisher: "Example Ltd",
    });
    try {
      await applyMigrations(pool);
      for (const id of [account, other]) {
        tokens[id] = randomBytes(32).toString("base64url");
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
          [id, `${id}@example.test`],
        );
        await pool.query(
          "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
          [createHash("sha256").update(tokens[id]!).digest("hex"), id],
        );
      }
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,phone,last_seen_at) VALUES ($1,$2,'Desk',$3,false,now()),($4,$2,'Phone',$5,true,now())",
        [computer, account, raw(app_), handset, raw(phone)],
      );
      await pool.query(
        "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',true)",
        [computer],
      );
      await pool.query(
        "INSERT INTO signin_endpoints(machine_id,public_key,enabled,last_seen_at) VALUES ($1,$2,true,now())",
        [computer, raw(endpoint)],
      );
      await pool.query(
        "INSERT INTO push_registrations(machine_id,token) VALUES ($1,'t')",
        [handset],
      );
      app = await createApp(
        pool,
        {
          DATABASE_URL: url,
          WEB_ORIGIN: origin,
          NODE_ENV: "test",
          HOST: "127.0.0.1",
          PORT: 3024,
          SESSION_SECRET: randomBytes(32).toString("hex"),
          CONTROL_ENABLED: "true",
          SIGNIN_AUTHORITY_ENABLED: "true",
          SIGNIN_MEDIA_ENABLED: "true",
        },
        { push },
      );

      // A phone hears of prompts only once its owner chose that.
      const first = ask();
      assert.equal(await report(first), 200);
      assert.deepEqual([knocks, await onPhone()], [[], []]);
      const saved = await app.inject({
        method: "POST",
        url: `/api/machines/${handset}/alerts`,
        headers: { origin, cookie: `remote_session=${tokens[account]}` },
        payload: {
          security: false,
          devices: false,
          people: false,
          prompts: true,
          quiet: null,
        },
      });
      assert.equal(saved.statusCode, 200);

      // Only this computer's own service is believed, and each report once.
      const second = ask();
      assert.equal(await report(second, outsider), 401);
      const nonce = randomUUID();
      assert.equal(await report(second, endpoint, nonce), 200);
      assert.equal(await report(second, endpoint, nonce), 409);
      assert.equal(await report({ ...ask(), program: "a\nb" }), 400);
      // Repeated while it is up: still one knock.
      assert.equal(await report(second), 200);
      await knocked(true);
      assert.equal(await alertsWait(pool, handset), true);
      assert.deepEqual(
        (await onPhone()).map(({ id, program }) => [id, program]),
        [[second.id, "Setup"]],
      );
      assert.equal(await alertsWait(pool, handset), false);
      const shown = await bell();
      assert.deepEqual(
        shown.map(({ id, name, publisher }) => [id, name, publisher]),
        [[second.id, "Desk", "Example Ltd"]],
      );
      assert.deepEqual(await bell(other), []);

      // Answered at the computer: gone everywhere, and it cannot come back.
      assert.equal(await report(null), 200);
      await knocked(true, false);
      assert.deepEqual([await onPhone(), await bell()], [[], []]);
      assert.equal(await report(second), 200);
      assert.deepEqual([await onPhone(), await bell()], [[], []]);
      assert.equal(knocks.length, 2);

      // A computer that falls silent takes its prompt along.
      await report(ask());
      assert.equal((await onPhone()).length, 1);
      await pool.query(
        "UPDATE computer_prompts SET seen_at=now()-interval '31 seconds'",
      );
      knocks.length = 0;
      await promptPhones(pool, push);
      await promptPhones(pool, push);
      assert.deepEqual(knocks, [false]);
      assert.deepEqual([await onPhone(), await bell()], [[], []]);

      // An ordinary program's question, told by the owner's app: next to Windows' own, and neither closes the other.
      const question = async (
        prompt: ReturnType<typeof ask> | null,
        signer = app_,
      ) => {
        const body = {
          version: 1 as const,
          machineId: computer,
          timestamp: Date.now(),
          nonce: randomUUID(),
          prompt,
          signature: "",
        };
        body.signature = sign(
          null,
          Buffer.from(signinPromptMessage(body, "program-question")),
          signer.privateKey,
        ).toString("base64");
        const answer = await app!.inject({
          method: "POST",
          url: "/api/agent/question",
          payload: body,
        });
        await settle();
        return answer.statusCode;
      };
      const asks = { ...ask(), program: "Notepad", publisher: "Save changes?" };
      assert.equal(await question(asks, endpoint), 401, "another key");
      await pool.query(
        "UPDATE computer_prompts SET closed_at=now() WHERE closed_at IS NULL",
      );
      assert.equal(await question(asks), 200);
      const prompt = ask();
      assert.equal(await report(prompt), 200);
      assert.deepEqual(
        (await onPhone()).map(({ id }) => id),
        [asks.id, prompt.id],
      );
      assert.equal(await report(null), 200);
      assert.deepEqual(
        (await bell()).map(({ id, publisher }) => [id, publisher]),
        [[asks.id, "Save changes?"]],
      );
      assert.equal(await question(null), 200);
      assert.deepEqual([await onPhone(), await bell()], [[], []]);

      // Somebody else who asks to connect: after a moment, until it is answered. The owner's own request is not news.
      const wants = async (who: string, age = "9 seconds") => {
        const id = randomUUID();
        await pool.query(
          `INSERT INTO view_sessions(id,account_id,machine_id,source,token_hash,expires_at,status,capability,approval,created_at)
           VALUES ($1,$2,$3,'desktop',$4,now()+interval '1 hour','requested','desktop:control','local',now()-$5::interval)`,
          [id, who, computer, randomUUID(), age],
        );
        return id;
      };
      await wants(account);
      await wants(other, "2 seconds");
      await wants(other, "3 minutes");
      assert.deepEqual([await onPhone(), await bell()], [[], []]);
      const person = await wants(other);
      // The computer has it on its screen from here on.
      await pool.query(
        "UPDATE view_sessions SET status='connecting' WHERE id=$1",
        [person],
      );
      knocks.length = 0;
      await promptPhones(pool, push);
      assert.deepEqual(knocks, [true]);
      assert.deepEqual(
        (await onPhone()).map(({ id, program }) => [id, program]),
        [[person, `${other}@example.test`]],
      );
      assert.deepEqual(
        (await bell()).map(({ id, publisher }) => [id, publisher]),
        [[person, "See and control"]],
      );
      await pool.query("UPDATE view_sessions SET status='active' WHERE id=$1", [
        person,
      ]);
      await promptPhones(pool, push);
      await knocked(true, false);
      assert.deepEqual([await onPhone(), await bell()], [[], []]);
      await pool.query("DELETE FROM view_sessions");

      // Without control from afar there is nothing to answer.
      await report(ask());
      await pool.query("UPDATE machine_access SET allow_control=false");
      assert.deepEqual([await onPhone(), await bell()], [[], []]);
      const logged = await pool.query(
        "SELECT count(*)::int AS n FROM audit_events WHERE machine_id=$1 AND action='windows.prompt.opened'",
        [computer],
      );
      assert.equal(logged.rows[0].n, 5);
    } finally {
      await app?.close();
      await pool.end();
      await admin.query(`DROP SCHEMA ${schema} CASCADE`);
      await admin.end();
    }
  },
);
