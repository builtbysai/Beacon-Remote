import { openDatabase } from "../src/database.js";
import { applyMigrations } from "../src/migrations.js";

if (!process.env.DATABASE_URL) throw new Error("DATABASE_URL required");
const pool = openDatabase(process.env.DATABASE_URL, "migration");
const client = await pool.connect();
try {
  await client.query("BEGIN");
  await client.query(
    "SELECT pg_advisory_xact_lock(hashtext('beacon-remote-migrations'))",
  );
  await applyMigrations(client);
  await client.query("COMMIT");
} catch (error) {
  await client.query("ROLLBACK");
  throw error;
} finally {
  client.release();
  await pool.end();
}
