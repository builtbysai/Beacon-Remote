import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { test } from "node:test";
import { Pool } from "pg";
import { applyMigrations } from "../src/migrations.js";
import { issueRecovery } from "../src/operator-recovery.js";

test(
  "an operator's two-step reset signs every browser out and is written to the account's activity",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = process.env.TEST_DATABASE_URL!;
    assert.match(new URL(url).pathname, /_test$/);
    const pool = new Pool({ connectionString: url });
    await applyMigrations(pool);
    const id = randomUUID();
    const email = `${id}@example.test`;
    const digest = (value: string) =>
      createHash("sha256").update(value).digest("hex");
    const count = async (sql: string) => (await pool.query(sql, [id])).rowCount;
    try {
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,$2,'x')",
        [id, email],
      );
      await pool.query(
        "INSERT INTO browser_sessions VALUES ($1,$2,now()+interval '8 hours')",
        [digest(randomBytes(32).toString("base64url")), id],
      );
      await pool.query(
        "INSERT INTO account_mfa(account_id,secret,enabled_at) VALUES ($1,$2,now())",
        [id, randomBytes(60)],
      );

      // A plain link changes nothing else.
      const plain = await issueRecovery(pool, email.toUpperCase(), false);
      assert.match(plain, /^[A-Za-z0-9_-]{43}$/);
      assert.equal(
        await count("SELECT 1 FROM browser_sessions WHERE account_id=$1"),
        1,
      );
      assert.equal(
        await count("SELECT 1 FROM account_mfa WHERE account_id=$1"),
        1,
      );

      await issueRecovery(pool, email, true);
      assert.equal(
        await count("SELECT 1 FROM account_mfa WHERE account_id=$1"),
        0,
      );
      assert.equal(
        await count("SELECT 1 FROM browser_sessions WHERE account_id=$1"),
        0,
      );
      assert.equal(
        await count(
          "SELECT 1 FROM audit_events WHERE account_id=$1 AND action='account.mfa.reset-by-operator'",
        ),
        1,
      );
      assert.equal(
        await count("SELECT 1 FROM account_recoveries WHERE account_id=$1"),
        2,
      );
      await assert.rejects(
        issueRecovery(pool, `${randomUUID()}@example.test`, true),
        /No account/,
      );
    } finally {
      await pool.query("DELETE FROM accounts WHERE id=$1", [id]);
      await pool.end();
    }
  },
);
