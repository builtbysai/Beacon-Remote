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
} from "../../../packages/protocol/src/index.js";

// ADR 0068: with console continuity on, the same ready worker reporting "owner-desktop" keeps its live lease; with it
// off, that report is refused and nothing continues.
for (const continuity of [true, false])
  test(
    `a sign-in lease ${continuity ? "continues" : "does not continue"} onto the owner's desktop with continuity ${continuity ? "on" : "off"}`,
    { skip: !process.env.TEST_DATABASE_URL, timeout: 30000 },
    async () => {
      const url = process.env.TEST_DATABASE_URL!;
      assert.equal(new URL(url).hostname, "127.0.0.1");
      assert.match(new URL(url).pathname, /_test$/);
      const admin = new Pool({ connectionString: url });
      const schema = `continuity_${randomUUID().replaceAll("-", "")}`;
      await admin.query(`CREATE SCHEMA ${schema}`);
      const pool = new Pool({
        connectionString: url,
        options: `-c search_path=${schema}`,
      });
      const origin = "https://remote.example.test";
      const account = randomUUID(),
        machine = randomUUID();
      const user = generateKeyPairSync("ed25519"),
        endpoint = generateKeyPairSync("ed25519"),
        worker = generateKeyPairSync("ed25519");
      const raw = (keys: typeof user) =>
        keys.publicKey.export({ format: "der", type: "spki" }).subarray(-32);
      const signature = (keys: typeof user, text: string) =>
        sign(null, Buffer.from(text), keys.privateKey).toString("base64");
      const browser = randomBytes(32).toString("base64url");
      let address = 1;
      const post = (path: string, payload: object = {}) =>
        app!.inject({
          method: "POST",
          url: path,
          headers: { origin, cookie: `remote_session=${browser}` },
          payload,
          remoteAddress: `198.51.100.${address++}`,
        });
      const base = () => ({
        version: 1 as const,
        machineId: machine,
        timestamp: Date.now(),
        nonce: randomUUID(),
        signature: "",
      });
      const instance = randomUUID();
      const beat = (state: "sign-in" | "owner-desktop") => {
        const value = {
          ...base(),
          instanceId: instance,
          consoleSessionId: 3,
          state,
          workerReady: true,
          workerPublicKey: raw(worker).toString("base64"),
        };
        value.signature = signature(endpoint, signinHeartbeatMessage(value));
        return value;
      };
      const live = async (lease: string) =>
        (
          await pool.query(
            `SELECT 1 ${signinLeaseJoins} WHERE s.id=$1 AND ${signinLiveLease}`,
            [lease],
          )
        ).rowCount === 1;
      let app: Awaited<ReturnType<typeof createApp>> | undefined;
      try {
        await applyMigrations(pool);
        await pool.query(
          "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
          [account, `${account}@example.test`],
        );
        await pool.query(
          "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Continuity fixture',$3)",
          [machine, account, raw(user)],
        );
        await pool.query(
          "INSERT INTO machine_access(machine_id,mode,allow_control) VALUES ($1,'trusted',true)",
          [machine],
        );
        await pool.query(
          "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
          [createHash("sha256").update(browser).digest("hex"), account],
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
          ...(continuity
            ? { CONSOLE_CONTINUITY_ENABLED: "true" as const }
            : {}),
        });
        const binding = {
          ...base(),
          publicKey: raw(endpoint).toString("base64"),
        };
        binding.signature = signature(user, signinBindingMessage(binding));
        assert.equal(
          (await post("/api/agent/signin-binding", binding)).statusCode,
          200,
        );
        const ready = await post("/api/signin/heartbeat", beat("sign-in"));
        assert.equal(ready.statusCode, 200);
        // Only a continuity backend adds the field; installed hosts reject unknown reply fields.
        assert.equal(ready.json().consoleContinuity, continuity || undefined);
        const grant = await post(`/api/machines/${machine}/signin-leases`);
        assert.equal(grant.statusCode, 200);
        const lease = grant.json().id as string;
        assert.equal(await live(lease), true);
        // How long the renewals may go on for, in whole minutes from the start, and what the next one gives.
        const renewed = async () => {
          const reply = await post(`/api/signin/leases/${lease}/renew`);
          assert.equal(reply.statusCode, 200);
          const left = reply.json().expiresAtMillis - Date.now();
          assert.ok(left > 0 && left <= 15_500);
          return Number(
            (
              await pool.query(
                "SELECT round(extract(epoch FROM deadline-created_at)/60) AS minutes FROM signin_leases WHERE id=$1",
                [lease],
              )
            ).rows[0].minutes,
          );
        };
        assert.equal(await renewed(), 5);

        // The owner signs in; the same worker reports that it continues on their desktop.
        const onward = await post(
          "/api/signin/heartbeat",
          beat("owner-desktop"),
        );
        assert.equal(onward.statusCode, continuity ? 200 : 409);
        assert.equal(await live(lease), continuity);
        if (continuity) {
          // On the owner's desktop it is their whole session, still renewed every 15 seconds.
          assert.equal(await renewed(), 12 * 60);
          const state = await app.inject({
            method: "GET",
            url: `/api/machines/${machine}/signin-authority`,
            headers: { origin, cookie: `remote_session=${browser}` },
          });
          assert.equal(state.json().state, "signed-in");
          // Anything else that ends a sign-in lease still ends it: a different worker instance here.
          const other = {
            ...beat("owner-desktop"),
            instanceId: randomUUID(),
          };
          other.signature = signature(endpoint, signinHeartbeatMessage(other));
          assert.equal(
            (await post("/api/signin/heartbeat", other)).statusCode,
            200,
          );
          assert.equal(await live(lease), false);
        }
      } finally {
        await app?.close();
        await pool.end();
        await admin.query(`DROP SCHEMA ${schema} CASCADE`);
        await admin.end();
      }
    },
  );
