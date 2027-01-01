// Slows down repeated wrong passwords for one address, wherever they come from, without ever locking the account:
// a lockout would let anyone who knows the address keep its owner out. The pace is kept per address, whether or
// not it has an account, so how long an answer takes says nothing about who has one.
import { createHash } from "node:crypto";

/** Wrong passwords that cost nothing, within the window. */
export const FREE_TRIES = 5;
const WINDOW_MILLIS = 15 * 60_000;
/** Addresses remembered at once; the oldest is forgotten first. */
const MAX_ADDRESSES = 20_000;

type Entry = { failures: number; since: number; busy: boolean };

export type PasswordPace = ReturnType<typeof createPasswordPace>;

export function createPasswordPace({
  baseMillis = 1000,
  maxMillis = 30_000,
  now = () => Date.now(),
  sleep = (millis: number) =>
    new Promise<void>((resolve) => setTimeout(resolve, millis)),
} = {}) {
  const entries = new Map<string, Entry>();
  const key = (address: string) =>
    createHash("sha256").update(address.trim().toLowerCase()).digest("hex");
  const current = (id: string) => {
    const entry = entries.get(id);
    if (entry && now() - entry.since > WINDOW_MILLIS && !entry.busy) {
      entries.delete(id);
      return undefined;
    }
    return entry;
  };
  /** How long the next try for this address waits before its password is checked. */
  const delayFor = (failures: number) =>
    failures < FREE_TRIES
      ? 0
      : Math.min(maxMillis, baseMillis * 2 ** (failures - FREE_TRIES));

  return {
    /**
     * Waits this address's turn. Returns null while another try for it is still waiting or being checked, so tries
     * cannot be stacked up in parallel; otherwise a function to call with whether the password was right.
     */
    async turn(address: string): Promise<((valid: boolean) => void) | null> {
      const id = key(address);
      let entry = current(id);
      if (entry?.busy) return null;
      if (!entry) {
        if (entries.size >= MAX_ADDRESSES) {
          const oldest = entries.keys().next().value;
          if (oldest !== undefined) entries.delete(oldest);
        }
        entry = { failures: 0, since: now(), busy: false };
        entries.set(id, entry);
      }
      entry.busy = true;
      const held = entry;
      try {
        const wait = delayFor(held.failures);
        if (wait) await sleep(wait);
      } catch (error) {
        held.busy = false;
        throw error;
      }
      let done = false;
      return (valid: boolean) => {
        if (done) return;
        done = true;
        held.busy = false;
        if (valid) {
          entries.delete(id);
          return;
        }
        if (now() - held.since > WINDOW_MILLIS) {
          held.failures = 0;
          held.since = now();
        }
        held.failures = Math.min(held.failures + 1, 1_000_000);
      };
    },
  };
}
