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
import { signinLeaseJoins, signinLiveLease } from "../src/signin-shared.js";
import {
  signinBindingMessage,
  signinHeartbeatMessage,
  signinLeaseProofMessage,
} from "../../../packages/protocol/src/index.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

// ADR 0097. The server names the browser; the computer has its own list and the last word (signin_lease.rs).
test(
  "a person connects the owner's way only while the owner allows it and the computer approved that browser",
  { skip: !process.env.TEST_DATABASE_URL, timeout: 40000 },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.equal(new URL(url).hostname, "127.0.0.1");
    assert.match(new URL(url).pathname, /_test$/);
    const admin = new Pool({ connectionString: url });
    const schema = `person_${randomUUID().replaceAll("-", "")}`;
    await admin.query(`CREATE SCHEMA ${schema}`);
    const pool = new Pool({
      connectionString: url,
      options: `-c search_path=${schema}`,
    });
    const origin = "https://remote.example.test";
    const machine = randomUUID();
    const relationship = randomUUID();
    const user = generateKeyPairSync("ed25519"),
      endpoint = generateKeyPairSync("ed25519");
    const raw = (keys: typeof user) =>
      keys.publicKey.export({ format: "der", type: "spki" }).subarray(-32);
    const signature = (keys: typeof user, text: string) =>
      sign(null, Buffer.from(text), keys.privateKey).toString("base64");
    const someone = () => ({
      id: randomUUID(),
      browser: randomBytes(32).toString("base64url"),
      key: randomBytes(32).toString("base64url"),
    });
    const owner = someone(),
      person = someone(),
      stranger = someone();
    type Who = typeof owner;
    let app: Awaited<ReturnType<typeof createApp>> | undefined;
    let address = 1;
    const call = (
      method: "GET" | "POST",
      path: string,
      who: Who | null,
      payload?: object,
    ) =>
      app!.inject({
        method,
        url: path,
        headers: who
          ? { origin, cookie: `remote_session=${who.browser}` }
          : { origin },
        ...(payload ? { payload } : {}),
        remoteAddress: `198.51.100.${address++}`,
      });
    const base = () => ({
      version: 1 as const,
      machineId: machine,
      timestamp: Date.now(),
      nonce: randomUUID(),
      signature: "",
    });
    let instance = randomUUID();
    // A worker serves one connection; a new one comes up afterwards.
    const worker = async () => {
      instance = randomUUID();
      const value = {
        ...base(),
        instanceId: instance,
        consoleSessionId: 3,
        state: "owner-desktop" as "sign-in" | "owner-desktop",
        workerReady: true,
        workerPublicKey: raw(generateKeyPairSync("ed25519")).toString("base64"),
      };
      for (const state of ["sign-in", "owner-desktop"] as const) {
        value.state = state;
        value.nonce = randomUUID();
        value.signature = signature(endpoint, signinHeartbeatMessage(value));
        assert.equal(
          (await call("POST", "/api/signin/heartbeat", null, value)).statusCode,
          200,
        );
      }
    };
    const reserve = (who: Who) =>
      call("POST", `/api/machines/${machine}/signin-leases`, who, {});
    const connect = async (who: Who) => {
      const made = await reserve(who);
      assert.equal(made.statusCode, 200, made.body);
      return made.json().id as string;
    };
    const live = async (lease: string) =>
      (
        await pool.query(
          `SELECT 1 ${signinLeaseJoins} WHERE s.id=$1 AND ${signinLiveLease}`,
          [lease],
        )
      ).rowCount === 1;
    const authorize = async (lease: string) => {
      const proof = {
        ...base(),
        leaseId: lease,
        instanceId: instance,
        consoleSessionId: 3,
      };
      proof.signature = signature(endpoint, signinLeaseProofMessage(proof));
      return call("POST", "/api/signin/authorize", null, proof);
    };
    const state = async (who: Who) =>
      call("GET", `/api/machines/${machine}/signin-authority`, who);
    const allow = (on: boolean) =>
      pool.query("UPDATE support_relationships SET may_admin=$2 WHERE id=$1", [
        relationship,
        on,
      ]);
    const approve = (keys: string[]) =>
      pool.query(
        "UPDATE signin_endpoints SET person_viewers=$2 WHERE machine_id=$1",
        [machine, keys],
      );
    const noted = async (action: string) =>
      (
        await pool.query(
          "SELECT account_id FROM audit_events WHERE action=$1 AND machine_id=$2",
          [action, machine],
        )
      ).rows.map((row) => row.account_id as string);
    const start = (offered: boolean) =>
      createApp(pool, {
        DATABASE_URL: url,
        WEB_ORIGIN: origin,
        NODE_ENV: "test",
        HOST: "127.0.0.1",
        PORT: 3010,
        SESSION_SECRET: randomBytes(32).toString("hex"),
        CONTROL_ENABLED: "true",
        SIGNIN_AUTHORITY_ENABLED: "true",
        SIGNIN_MEDIA_ENABLED: "true",
        CONSOLE_CONTINUITY_ENABLED: "true",
        ...(offered ? { PERSON_ADMINISTRATOR_ENABLED: "true" as const } : {}),
      });
    try {
      await applyMigrations(pool);
      for (const who of [owner, person, stranger]) {
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
          [who.id, `${who.id}@example.test`],
        );
        await pool.query(
          "INSERT INTO viewer_browsers(id,account_id,viewer_key,label) VALUES ($1,$2,$3,'Fixture')",
          [randomUUID(), who.id, who.key],
        );
        await pool.query(
          "INSERT INTO browser_sessions(token_hash,account_id,expires_at,viewer_key) VALUES ($1,$2,now()+interval '1 hour',$3)",
          [sha(who.browser), who.id, who.key],
        );
      }
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Desk',$3)",
        [machine, owner.id, raw(user)],
      );
      await pool.query(
        "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',true)",
        [machine],
      );
      await pool.query(
        `INSERT INTO support_relationships(id,machine_id,helper_account_id,capability,expires_at)
         VALUES ($1,$2,$3,'desktop:control',now()+interval '1 day')`,
        [relationship, machine, person.id],
      );
      app = await start(true);
      const binding = {
        ...base(),
        publicKey: raw(endpoint).toString("base64"),
      };
      binding.signature = signature(user, signinBindingMessage(binding));
      assert.equal(
        (await call("POST", "/api/agent/signin-binding", null, binding))
          .statusCode,
        200,
      );
      await worker();

      // Each half alone is not enough, and somebody else's approved browser is not either.
      assert.equal((await reserve(person)).statusCode, 404, "nothing allowed");
      await allow(true);
      assert.equal((await reserve(person)).statusCode, 404, "not approved");
      await approve([person.key]);
      await allow(false);
      assert.equal((await reserve(person)).statusCode, 404, "not allowed");
      await allow(true);
      await approve([stranger.key]);
      assert.equal((await reserve(person)).statusCode, 404, "other browser");
      assert.equal((await reserve(stranger)).statusCode, 404);
      assert.equal((await state(person)).statusCode, 404);
      await approve([person.key]);
      assert.equal((await reserve(stranger)).statusCode, 404);
      assert.equal((await state(person)).json().connectable, true);

      // Both: the computer hears which browser, the owner hears who.
      const first = await connect(person);
      assert.equal(await live(first), true);
      const told = (await authorize(first)).json();
      assert.equal(told.personKey, person.key);
      assert.equal(told.controller, `${person.id}@example.test`);
      assert.deepEqual(await noted("support.administrator.connected"), [
        owner.id,
      ]);
      const notice = async () =>
        (
          await pool.query(
            "SELECT 1 FROM account_notices WHERE account_id=$1 AND kind='helper-connected'",
            [owner.id],
          )
        ).rowCount;
      for (let tries = 0; tries < 40 && !(await notice()); tries++)
        await new Promise((done) => setTimeout(done, 50));
      assert.equal(await notice(), 1);

      // The owner sees it in their sessions, with who; the person sees the computer, and only their own browser.
      const seen = (await call("GET", "/api/sessions", owner)).json().sessions;
      assert.deepEqual(
        seen.map((row: { controller: string }) => row.controller),
        [`${person.id}@example.test`],
      );
      const share = (await call("GET", "/api/shared", person)).json().shared[0];
      assert.deepEqual(share.administrator, {
        machineId: machine,
        identityKey: raw(user).toString("base64url"),
      });
      const browsers = (await call("GET", "/api/browsers", person)).json();
      assert.deepEqual(browsers.shared, [
        { id: machine, approved: [person.key] },
      ]);
      assert.deepEqual(browsers.machines, []);
      assert.deepEqual(
        (await call("GET", "/api/browsers", stranger)).json().shared,
        [],
      );

      // Taking away either half, a run-out share or a removed browser ends what is open.
      const ends = async (
        change: () => Promise<unknown>,
        back: () => Promise<unknown>,
        why: string,
      ) => {
        assert.equal(await live(first), true, `before: ${why}`);
        await change();
        assert.equal(await live(first), false, why);
        assert.equal((await authorize(first)).statusCode, 403, why);
        assert.equal(
          (await call("POST", `/api/signin/leases/${first}/renew`, person, {}))
            .statusCode,
          404,
          why,
        );
        await back();
      };
      const relation = (set: string) =>
        pool.query(`UPDATE support_relationships SET ${set} WHERE id=$1`, [
          relationship,
        ]);
      const browser = (set: string) =>
        pool.query(`UPDATE viewer_browsers SET ${set} WHERE viewer_key=$1`, [
          person.key,
        ]);
      await ends(
        () => allow(false),
        () => allow(true),
        "right taken away",
      );
      await ends(
        () => approve([]),
        () => approve([person.key]),
        "approval taken away",
      );
      await ends(
        () => relation("expires_at=now()-interval '1 second'"),
        () => relation("expires_at=now()+interval '1 day'"),
        "share ran out",
      );
      await ends(
        () => relation("capability='desktop:view'"),
        () => relation("capability='desktop:control'"),
        "view only",
      );
      await ends(
        () => browser("removed_at=now()"),
        () => browser("removed_at=NULL"),
        "browser removed",
      );

      // The owner goes first: the person's connection ends, and they cannot take the place back meanwhile.
      assert.equal((await reserve(owner)).statusCode, 409);
      assert.equal(await live(first), false);
      await worker();
      assert.equal((await state(person)).json().connectable, false);
      assert.equal((await state(person)).json().ownerFirst, true);
      assert.equal((await reserve(person)).statusCode, 409);
      const owners = await connect(owner);
      const own = (await authorize(owners)).json();
      assert.equal("personKey" in own, false, "the owner is not a person");
      assert.equal((await state(person)).json().connectable, false);
      assert.equal((await reserve(person)).statusCode, 409);
      assert.equal(await live(owners), true);
      assert.equal(
        (
          await call("POST", `/api/signin/leases/${owners}/stop`, person, {})
        ).json().changed,
        false,
      );

      // Switched off on the server: nobody new, and nothing left over from before.
      await call("POST", `/api/signin/leases/${owners}/stop`, owner, {});
      await worker();
      const last = await connect(person);
      await app.close();
      app = await start(false);
      await app.ready();
      assert.equal(await live(last), false);
      assert.equal((await reserve(person)).statusCode, 404);
      assert.equal((await state(person)).statusCode, 404);
      assert.equal(
        (await call("GET", "/api/shared", person)).json().shared[0]
          .administrator,
        null,
      );
    } finally {
      await app?.close();
      await pool.end();
      await admin.query(`DROP SCHEMA ${schema} CASCADE`);
      await admin.end();
    }
  },
);
