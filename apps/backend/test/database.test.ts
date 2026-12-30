import assert from "node:assert/strict";
import test from "node:test";
import { openDatabase } from "../src/database.js";

const url = process.env.TEST_DATABASE_URL;

test(
  "the server's questions are never compiled and never hold a connection for long; a migration never waits long",
  { skip: !url },
  async () => {
    const setting = async (use: "server" | "migration", name: string) => {
      const pool = openDatabase(url!, use);
      try {
        return (await pool.query(`SHOW ${name}`)).rows[0][name];
      } finally {
        await pool.end();
      }
    };
    assert.equal(await setting("server", "jit"), "off");
    assert.equal(await setting("server", "statement_timeout"), "30s");
    assert.equal(await setting("migration", "jit"), "off");
    assert.equal(await setting("migration", "lock_timeout"), "10s");
    assert.equal(await setting("migration", "statement_timeout"), "0");
  },
);
