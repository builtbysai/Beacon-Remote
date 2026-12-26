import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { Pool } from "pg";

const script = (name: string, database: string) =>
  promisify(execFile)(
    process.execPath,
    [
      "--import",
      "tsx",
      fileURLToPath(new URL(`../scripts/${name}.ts`, import.meta.url)),
    ],
    { env: { ...process.env, NODE_ENV: "test", DATABASE_URL: database } },
  );

// A release runs these two scripts, in this order, against the database the last release left behind.
test(
  "a release migrates and verifies a new database, and again with two people connected",
  { skip: !process.env.TEST_DATABASE_URL },
  async () => {
    const url = new URL(process.env.TEST_DATABASE_URL!);
    assert.equal(url.hostname, "127.0.0.1");
    assert.match(url.pathname, /_test$/);
    const admin = new Pool({ connectionString: url.toString() });
    const name = `beacon_remote_release_${randomUUID().replaceAll("-", "")}_test`;
    let created = false;
    let pool: Pool | undefined;
    try {
      await admin.query(`CREATE DATABASE "${name}"`);
      created = true;
      url.pathname = `/${name}`;
      await script("migrate", url.toString());
      await script("verify-schema", url.toString());
      pool = new Pool({ connectionString: url.toString(), max: 1 });
      const account = randomUUID();
      const machine = randomUUID();
      await pool.query(
        "INSERT INTO accounts(id,email,password_hash) VALUES ($1,'release@example.test','fixture')",
        [account],
      );
      await pool.query(
        "INSERT INTO machines(id,account_id,name,public_key,viewer_limit) VALUES ($1,$2,'shared',decode(repeat('04',32),'hex'),4)",
        [machine, account],
      );
      const connect = (driving: boolean) =>
        pool!.query(
          "INSERT INTO view_sessions(id,account_id,machine_id,source,token_hash,expires_at,status,driving) VALUES ($1,$2,$3,'desktop',$4,now()+interval '1 hour','active',$5)",
          [randomUUID(), account, machine, randomUUID(), driving],
        );
      await connect(true);
      await connect(false);
      await script("migrate", url.toString());
      await script("verify-schema", url.toString());
      await assert.rejects(connect(true), /view_sessions_one_driver/);
    } finally {
      await pool?.end();
      if (created) await admin.query(`DROP DATABASE "${name}"`);
      await admin.end();
    }
  },
);
