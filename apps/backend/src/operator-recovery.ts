import { createHash, randomBytes } from "node:crypto";
import type { Pool } from "pg";

/**
 * Operator-only (ADR 0026): a one-time recovery link for an account, as the token to put in the link.
 * With `resetMfa`, two-step sign-in is removed for someone who lost both the password and the authenticator; every
 * browser signed in to the account is signed out at the same moment and the reset is written to the account's
 * activity, so a session left open elsewhere does not outlive the reset unnoticed.
 */
export async function issueRecovery(
  pool: Pool,
  email: string,
  resetMfa: boolean,
): Promise<string> {
  const client = await pool.connect();
  try {
    await client.query("BEGIN");
    const account = await client.query<{ id: string }>(
      "SELECT id FROM accounts WHERE lower(email)=lower($1)",
      [email],
    );
    if (!account.rowCount) throw new Error("No account with that email");
    const id = account.rows[0]!.id;
    if (resetMfa) {
      await client.query("DELETE FROM account_mfa WHERE account_id=$1", [id]);
      await client.query("DELETE FROM browser_sessions WHERE account_id=$1", [
        id,
      ]);
      await client.query(
        "INSERT INTO audit_events(account_id,action) VALUES ($1,'account.mfa.reset-by-operator')",
        [id],
      );
    }
    const token = randomBytes(32).toString("base64url");
    await client.query(
      "INSERT INTO account_recoveries VALUES ($1,$2,now()+interval '30 minutes',NULL)",
      [createHash("sha256").update(token).digest("hex"), id],
    );
    await client.query("COMMIT");
    return token;
  } catch (error) {
    await client.query("ROLLBACK").catch(() => undefined);
    throw error;
  } finally {
    client.release();
  }
}
