import { Pool } from "pg";

/**
 * How the server and the release's migration talk to PostgreSQL.
 *
 * `jit=off`: PostgreSQL guesses the cost of our larger questions far too high, and compiled hundreds of functions for
 * ones that take half a millisecond. A compilation cannot be interrupted and needs a lot of memory, so a few at once
 * filled the database's memory and held every connection for over an hour.
 */
const settings = {
  /** Requests: nothing here takes more than moments, so a stuck question gives its connection back. */
  server: "-c jit=off -c statement_timeout=30s",
  /** The old server keeps answering meanwhile, and everything queues behind a migration that waits for a table. */
  migration: "-c jit=off -c lock_timeout=3s",
};

export function openDatabase(url: string, use: keyof typeof settings) {
  return new Pool({ connectionString: url, max: 8, options: settings[use] });
}
