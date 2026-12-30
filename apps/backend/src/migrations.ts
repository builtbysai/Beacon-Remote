import { createHash } from "node:crypto";
import { readdir, readFile } from "node:fs/promises";
import type { PoolClient } from "pg";

const directory = new URL("../migrations/", import.meta.url);

/** Every numbered migration in order. Adding a migration needs no other edit. */
export async function migrationFiles() {
  const names = (await readdir(directory))
    .filter((file) => /^[0-9]{3}_.+\.sql$/.test(file))
    .sort();
  return Promise.all(
    names.map(async (name) => ({
      name,
      sql: await readFile(new URL(name, directory), "utf8"),
    })),
  );
}

export async function applyMigrations(db: {
  query: (sql: string) => Promise<unknown>;
}) {
  for (const { sql } of await migrationFiles()) await db.query(sql);
}

/** A table was busy for longer than a migration may wait, or the two waited for each other. */
const busy = (error: unknown) =>
  ["55P03", "40P01"].includes((error as { code?: string }).code ?? "");

/**
 * Only what this database has not had yet, or has had with other content: the old server keeps answering meanwhile, and
 * going through all of them again would lock every table. All in one transaction, so the server never sees half of it.
 */
export async function applyNewMigrations(
  client: PoolClient,
  files: { name: string; sql: string }[],
  { tries = 5, pause = 1000 } = {},
): Promise<string[]> {
  for (let attempt = 1; ; attempt++) {
    await client.query("BEGIN");
    try {
      await client.query(
        "SELECT pg_advisory_xact_lock(hashtext('beacon-remote-migrations'))",
      );
      await client.query(
        "CREATE TABLE IF NOT EXISTS applied_migrations(name text PRIMARY KEY, content text NOT NULL, at timestamptz NOT NULL DEFAULT now())",
      );
      const had = new Map(
        (
          await client.query<{ name: string; content: string }>(
            "SELECT name,content FROM applied_migrations",
          )
        ).rows.map((row) => [row.name, row.content]),
      );
      const applied: string[] = [];
      for (const { name, sql } of files) {
        const content = createHash("sha256")
          .update(sql.replaceAll("\r\n", "\n"))
          .digest("hex");
        if (had.get(name) === content) continue;
        await client.query(sql);
        await client.query(
          "INSERT INTO applied_migrations(name,content) VALUES ($1,$2) ON CONFLICT (name) DO UPDATE SET content=$2, at=now()",
          [name, content],
        );
        applied.push(name);
      }
      await client.query("COMMIT");
      return applied;
    } catch (error) {
      await client.query("ROLLBACK");
      if (!busy(error) || attempt >= tries) throw error;
      await new Promise((resolve) => setTimeout(resolve, pause));
    }
  }
}
