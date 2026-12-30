import { openDatabase } from "../src/database.js";
import { applyNewMigrations, migrationFiles } from "../src/migrations.js";

if (!process.env.DATABASE_URL) throw new Error("DATABASE_URL required");
const pool = openDatabase(process.env.DATABASE_URL, "migration");
const client = await pool.connect();
try {
  const started = Date.now();
  const applied = await applyNewMigrations(client, await migrationFiles());
  console.log(
    applied.length
      ? `Applied ${applied.length} migrations in ${Date.now() - started} ms: ${applied[0]} to ${applied.at(-1)}`
      : "No new migrations",
  );
} finally {
  client.release();
  await pool.end();
}
