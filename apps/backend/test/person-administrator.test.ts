import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";

const sha = (value: string) => createHash("sha256").update(value).digest("hex");

test(
  "administrator prompts are the owner's choice for one person, after a new sign-in, and always possible to take away",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const origin = "https://remote.example.test";
    const config = {
      DATABASE_URL: url,
      WEB_ORIGIN: origin,
      NODE_ENV: "test" as const,
      HOST: "127.0.0.1",
      PORT: 3031,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true" as const,
    };
    const off = await createApp(pool, config);
    const on = await createApp(pool, {
      ...config,
      SIGNIN_AUTHORITY_ENABLED: "true",
      SIGNIN_MEDIA_ENABLED: "true",
      PERSON_ADMINISTRATOR_ENABLED: "true",
    });
    await Promise.all([off.ready(), on.ready()]);
    const made: string[] = [];
    const person = async () => {
      const id = randomUUID();
      const token = randomBytes(32).toString("base64url");
      made.push(id);
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'fixture')",
        [id, `${id}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions(token_hash,account_id,expires_at) VALUES ($1,$2,now()+interval '1 hour')",
        [sha(token), id],
      );
      return {
        id,
        token,
        headers: { origin, cookie: `remote_session=${token}` },
      };
    };
    const owner = await person();
    const helper = await person();
    const machine = randomUUID();
    const share = async (settings: object = {}) => {
      const made = await on.inject({
        method: "POST",
        url: `/api/machines/${machine}/relationships`,
        headers: owner.headers,
        payload: {
          email: `${helper.id}@example.test`,
          capability: "desktop:control",
          days: 7,
          ...settings,
        },
      });
      assert.equal(made.statusCode, 200);
      return made.json().id as string;
    };
    const allow = async (
      id: string,
      allowed: boolean,
      who: { headers: Record<string, string> } = owner,
      app = on,
    ) =>
      (
        await app.inject({
          method: "POST",
          url: `/api/relationships/${id}/administrator`,
          headers: who.headers,
          payload: { allowed },
        })
      ).statusCode;
    const allowed = async () =>
      (
        await pool.query(
          "SELECT may_admin FROM support_relationships WHERE machine_id=$1 AND revoked_at IS NULL",
          [machine],
        )
      ).rows[0].may_admin as boolean;
    try {
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key) VALUES ($1,$2,'Desk',$3)",
        [machine, owner.id, randomBytes(32)],
      );
      let id = await share();
      assert.equal(await allowed(), false, "off for everyone");
      assert.equal(await allow(id, true, owner, off), 503);
      assert.equal(await allow(id, true, helper), 409, "not by the person");
      assert.equal(
        await allow(id, true, {
          headers: { ...owner.headers, origin: "https://other.example" },
        }),
        403,
      );
      await pool.query(
        "UPDATE browser_sessions SET authenticated_at=now()-interval '1 hour' WHERE account_id=$1",
        [owner.id],
      );
      assert.equal(await allow(id, true), 403, "an old sign-in is not enough");
      assert.equal(await allowed(), false);
      await pool.query(
        "UPDATE browser_sessions SET authenticated_at=now() WHERE account_id=$1",
        [owner.id],
      );
      assert.equal(await allow(id, true), 200);
      assert.equal(await allowed(), true);
      // Off works from an old sign-in and where the feature is off.
      await pool.query(
        "UPDATE browser_sessions SET authenticated_at=now()-interval '1 hour' WHERE account_id=$1",
        [owner.id],
      );
      assert.equal(await allow(id, false, owner, off), 200);
      assert.equal(await allowed(), false);
      await pool.query(
        "UPDATE browser_sessions SET authenticated_at=now() WHERE account_id=$1",
        [owner.id],
      );
      assert.equal(await allow(id, true), 200);
      const log = await pool.query(
        "SELECT action FROM audit_events WHERE machine_id=$1 AND action LIKE 'support.administrator.%' ORDER BY id",
        [machine],
      );
      assert.deepEqual(
        log.rows.map((row) => row.action.split(".").pop()),
        ["allowed", "removed", "allowed"],
      );
      // Sharing again starts without it, and somebody with less than everything cannot get it.
      id = await share();
      assert.equal(await allowed(), false);
      for (const less of [
        { capability: "desktop:view" },
        { tools: ["files"] },
      ]) {
        id = await share(less);
        assert.equal(await allow(id, true), 409);
      }
      id = await share();
      await pool.query(
        "UPDATE support_relationships SET expires_at=now()-interval '1 minute' WHERE id=$1",
        [id],
      );
      assert.equal(await allow(id, true), 409, "expired");
    } finally {
      await pool.query("DELETE FROM machines WHERE id=$1", [machine]);
      await pool.query("DELETE FROM accounts WHERE id=ANY($1::uuid[])", [made]);
      await Promise.all([off.close(), on.close()]);
      await pool.end();
    }
  },
);
