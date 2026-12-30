import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import test from "node:test";
import { Pool } from "pg";
import { applyNewMigrations, migrationFiles } from "../src/migrations.js";

const url = process.env.TEST_DATABASE_URL;

test(
  "a release runs each migration once, again only if it changed, and tries again when a table is busy",
  { skip: !url },
  async () => {
    const schema = `migrations_${randomUUID().replaceAll("-", "")}`;
    const admin = new Pool({ connectionString: url });
    const pool = new Pool({
      connectionString: url,
      options: `-c search_path=${schema} -c lock_timeout=100ms`,
    });
    await admin.query(`CREATE SCHEMA ${schema}`);
    const client = await pool.connect();
    const other = await pool.connect();
    try {
      const files = await migrationFiles();
      const all = files.map((file) => file.name);
      assert.deepEqual(await applyNewMigrations(client, files), all);
      assert.deepEqual(await applyNewMigrations(client, files), []);
      const next = {
        name: "999_next.sql",
        sql: "ALTER TABLE machines ADD COLUMN IF NOT EXISTS next text;",
      };
      // A question of the old server holds the table: the migration steps aside, then gets its turn.
      await other.query("BEGIN; SELECT 1 FROM machines");
      const waiting = applyNewMigrations(client, [...files, next], {
        tries: 20,
        pause: 50,
      });
      setTimeout(() => void other.query("COMMIT"), 400);
      assert.deepEqual(await waiting, [next.name]);
      next.sql += "\n-- corrected";
      assert.deepEqual(await applyNewMigrations(client, [...files, next]), [
        next.name,
      ]);
      // One that fails leaves nothing behind.
      const broken = {
        name: "999_x.sql",
        sql: "CREATE TABLE half(id int); SELECT nothing_like_this();",
      };
      await assert.rejects(applyNewMigrations(client, [...files, broken]));
      assert.equal(
        (await pool.query("SELECT to_regclass('half') AS half")).rows[0].half,
        null,
      );
    } finally {
      client.release();
      other.release();
      await pool.end();
      await admin.query(`DROP SCHEMA ${schema} CASCADE`);
      await admin.end();
    }
  },
);

test("the old server can keep running beside a new migration", async () => {
  // Migrations up to 060 went out while the server was stopped.
  for (const { name, sql } of await migrationFiles()) {
    if (name < "061") continue;
    if (/^-- needs the server stopped: .+/m.test(sql)) continue;
    assert.doesNotMatch(
      sql.replace(/--.*$/gm, ""),
      /\bDROP\s+(TABLE|COLUMN)\b|\bRENAME\b|\bSET\s+NOT\s+NULL\b|\bALTER\s+COLUMN\s+\S+\s+(SET\s+DATA\s+)?TYPE\b/i,
      `${name}: the old server still uses what this takes away. Do it one release later, or say why the server must stop.`,
    );
  }
});
