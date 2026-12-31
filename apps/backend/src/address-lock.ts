import type { Pool, PoolClient } from "pg";

/**
 * Runs `work` while no other request for the same address is inside it, so a check that the last email to this
 * address was long enough ago and the insert that records the next one cannot interleave with a twin request.
 * `work` runs on the locking connection, inside its transaction, so a full pool cannot leave the lock holder waiting.
 * The lock goes with the transaction, however `work` ends.
 */
export async function withAddressLock<T>(
  pool: Pool,
  purpose: string,
  address: string,
  work: (client: PoolClient) => Promise<T>,
): Promise<T> {
  const client = await pool.connect();
  try {
    await client.query("BEGIN");
    await client.query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))", [
      `${purpose}:${address.toLowerCase()}`,
    ]);
    const result = await work(client);
    await client.query("COMMIT");
    return result;
  } catch (error) {
    await client.query("ROLLBACK").catch(() => undefined);
    throw error;
  } finally {
    client.release();
  }
}
