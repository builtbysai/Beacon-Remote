import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { createApp } from "../src/app.js";
import { applyMigrations } from "../src/migrations.js";

// A browser left signed in for hours must not be able to add lasting access: turning on two-step
// sign-in (which signs every other browser out), adding or changing a team member, or remembering a
// helper on a computer. Each needs a sign-in within the last minutes; taking access away does not.
test(
  "lasting access needs a recent sign-in, and two-step setup never replaces a secret that is on",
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
      NODE_ENV: "test",
      HOST: "127.0.0.1",
      PORT: 3019,
      SESSION_SECRET: randomBytes(32).toString("hex"),
      CONTROL_ENABLED: "true",
    });
    await app.ready();
    const owner = randomUUID();
    const member = randomUUID();
    const machine = randomUUID();
    const token = randomBytes(32).toString("base64url");
    const digest = (value: string) =>
      createHash("sha256").update(value).digest("hex");
    let address = 1;
    const post = (path: string, payload: object) =>
      app.inject({
        method: "POST",
        url: path,
        headers: { origin, cookie: `remote_session=${token}` },
        remoteAddress: `198.51.100.${address++}`,
        payload,
      });
    const age = (minutes: number) =>
      pool.query(
        "UPDATE browser_sessions SET authenticated_at=now()-make_interval(mins=>$2) WHERE token_hash=$1",
        [digest(token), minutes],
      );
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash,email_verified) VALUES ($1,$2,'x',true),($3,$4,'x',true)",
        [owner, `${owner}@example.test`, member, `${member}@example.test`],
      );
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '8 hours')",
        [digest(token), owner],
      );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,last_seen_at) VALUES ($1,$2,'Fresh fixture',$3,now())",
        [machine, owner, randomBytes(32)],
      );
      const team = {
        email: `${member}@example.test`,
        role: "technician",
        mayRestart: true,
      };
      const remember = {
        email: `${member}@example.test`,
        capability: "desktop:control",
        days: 30,
      };

      // A session that is still live but was signed in long ago.
      await age(11);
      assert.equal((await post("/api/mfa/setup", {})).statusCode, 403);
      assert.equal(
        (await post("/api/mfa/enable", { code: "123456" })).statusCode,
        403,
      );
      assert.equal((await post("/api/team", team)).statusCode, 403);
      assert.equal(
        (await post(`/api/machines/${machine}/relationships`, remember))
          .statusCode,
        403,
      );
      assert.equal(
        (
          await pool.query("SELECT 1 FROM account_mfa WHERE account_id=$1", [
            owner,
          ])
        ).rowCount,
        0,
      );
      assert.equal(
        (
          await pool.query(
            "SELECT 1 FROM team_members WHERE owner_account_id=$1",
            [owner],
          )
        ).rowCount,
        0,
      );

      // Just signed in: the same requests go through.
      await age(0);
      assert.equal((await post("/api/team", team)).statusCode, 200);
      assert.equal(
        (await post(`/api/machines/${machine}/relationships`, remember))
          .statusCode,
        200,
      );
      const memberId = (
        await pool.query<{ id: string }>(
          "SELECT id FROM team_members WHERE owner_account_id=$1 AND removed_at IS NULL",
          [owner],
        )
      ).rows[0]!.id;
      assert.equal((await post("/api/mfa/setup", {})).statusCode, 200);

      // Once two-step sign-in is on, a second setup is refused and leaves the secret and codes alone.
      await pool.query(
        "UPDATE account_mfa SET enabled_at=now(),recovery=ARRAY['kept'] WHERE account_id=$1",
        [owner],
      );
      const before = (
        await pool.query("SELECT secret FROM account_mfa WHERE account_id=$1", [
          owner,
        ])
      ).rows[0].secret as Buffer;
      assert.equal((await post("/api/mfa/setup", {})).statusCode, 409);
      const after = (
        await pool.query(
          "SELECT secret,enabled_at,recovery FROM account_mfa WHERE account_id=$1",
          [owner],
        )
      ).rows[0];
      assert.ok(after.enabled_at);
      assert.deepEqual(after.recovery, ["kept"]);
      assert.ok(before.equals(after.secret));

      // Taking access away still works from an old session.
      await age(60);
      assert.equal(
        (await post(`/api/team/${memberId}/remove`, {})).statusCode,
        200,
      );
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=ANY($1::uuid[])", [
        [owner, member],
      ]);
      await app.close();
      await pool.end();
    }
  },
);
