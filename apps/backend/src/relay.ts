import { createHmac } from "node:crypto";
import type { Config } from "./config.js";

// Coturn REST credentials are short and re-issued while the session stays authorized (ADR 0021);
// they never decide how long a session lives. The username contains an opaque session ID,
// not an email or machine name.
export const RELAY_CREDENTIAL_MINUTES = 30;
export function relayExpiry(sessionCap: Date, now = Date.now()) {
  return new Date(
    Math.min(sessionCap.getTime(), now + RELAY_CREDENTIAL_MINUTES * 60_000),
  );
}
/**
 * ADR 0079: one relayed connection's part of what the relay may carry in pictures, in bits per second. Whole numbers,
 * between a usable picture and the most any picture takes.
 */
export function relayShare(total = 64_000_000, connections = 1) {
  return Math.floor(
    Math.min(16_000_000, Math.max(1_000_000, total / Math.max(1, connections))),
  );
}
// A reconnect passes its own `variant` so the relay sees a new user, not the dropped connection's
// still-allocated one (the relay refuses extra allocations per user with error 486).
export function relayCredentials(
  config: Config,
  id: string,
  expiresAt: Date,
  variant?: string,
) {
  if (!config.TURN_URLS || !config.TURN_SECRET)
    throw new Error("Relay unavailable");
  const expiresAtSeconds = Math.floor(expiresAt.getTime() / 1000);
  if (expiresAtSeconds <= Math.floor(Date.now() / 1000))
    throw new Error("Session expired");
  const username = `${expiresAtSeconds}:beacon-remote:${id}${variant ? `:${variant}` : ""}`;
  return {
    urls: config.TURN_URLS,
    username,
    credential: createHmac("sha1", config.TURN_SECRET)
      .update(username)
      .digest("base64"),
    expiresAtMillis: expiresAtSeconds * 1000,
  };
}
