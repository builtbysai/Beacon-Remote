import type { Pool } from "pg";

/** This many wrong passwords within the window are worth telling the owner about. */
export const WARN_AFTER = 5;

/**
 * Counts a wrong password for an account that exists. The owner's activity says so once per six hours at most, however
 * many attempts are made: otherwise someone guessing could push everything else out of the log.
 */
export async function countWrongPassword(pool: Pool, account: string) {
  const counted = await pool.query<{ failures: number }>(
    `INSERT INTO sign_in_failures AS f(account_id,failures,since) VALUES ($1,1,now())
     ON CONFLICT (account_id) DO UPDATE SET
       failures=CASE WHEN f.since<now()-interval '15 minutes' THEN 1 ELSE LEAST(f.failures+1,1000000) END,
       since=CASE WHEN f.since<now()-interval '15 minutes' THEN now() ELSE f.since END
     RETURNING failures`,
    [account],
  );
  if (counted.rows[0]!.failures < WARN_AFTER) return;
  await pool.query(
    `WITH warned AS (
       UPDATE sign_in_failures SET warned_at=now()
       WHERE account_id=$1 AND (warned_at IS NULL OR warned_at<now()-interval '6 hours') RETURNING account_id)
     INSERT INTO audit_events(account_id,action) SELECT account_id,'account.signin.password-failed' FROM warned`,
    [account],
  );
}
