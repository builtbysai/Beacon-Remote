// Operator-only: issue a one-time password recovery link for an account (ADR 0026).
//   create-recovery.js <email> [--reset-mfa]
// --reset-mfa also removes the account's two-step sign-in, for someone who lost both the
// password and the authenticator. Confirm who is asking before running this. Never log the link.
import { Pool } from "pg";
import { issueRecovery } from "../src/operator-recovery.js";

if (!process.env.DATABASE_URL) throw new Error("DATABASE_URL required");
const [email, ...flags] = process.argv.slice(2);
if (!email) throw new Error("usage: create-recovery <email> [--reset-mfa]");
const origin = new URL(
  process.env.WEB_ORIGIN ?? "https://remote.builtbysai.com",
);
if (origin.protocol !== "https:") throw new Error("HTTPS required");
const pool = new Pool({ connectionString: process.env.DATABASE_URL });
try {
  const token = await issueRecovery(pool, email, flags.includes("--reset-mfa"));
  console.log(`${origin.origin}/#recover=${token}`);
} finally {
  await pool.end();
}
