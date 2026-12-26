// The password fallback (ADR 0075): at least 8 characters, no composition rules, and not one from a known data leak.
import { createHash } from "node:crypto";
import { hash, verify } from "@node-rs/argon2";
import { z } from "zod";

export const newPassword = z.string().min(8).max(512);
/** What password_hash holds for an account without a password. */
export const NO_PASSWORD = "!";

const dummy = hash(createHash("sha256").update("no such account").digest());
/** Whether the password is the account's. Takes as long when there is no account or no password. */
export async function passwordMatches(
  stored: string | undefined,
  password: string,
): Promise<boolean> {
  const real = stored !== undefined && stored !== NO_PASSWORD;
  const matches = await verify(real ? stored : await dummy, password);
  return real && matches;
}

export type LeakCheck = (password: string) => Promise<boolean>;
/**
 * Asks Have I Been Pwned whether a password is in a known leak. Only the first five characters of its SHA-1 leave the
 * server, and the padded answer hides how many matched. If the service cannot be asked the password is accepted: a
 * fallback check must not close sign-up.
 */
export const leakedPassword: LeakCheck = async (password) => {
  const sum = createHash("sha1").update(password).digest("hex").toUpperCase();
  try {
    const response = await fetch(
      `https://api.pwnedpasswords.com/range/${sum.slice(0, 5)}`,
      {
        headers: { "Add-Padding": "true" },
        signal: AbortSignal.timeout(3000),
      },
    );
    if (!response.ok) return false;
    const rest = sum.slice(5);
    return (await response.text()).split("\n").some((line) => {
      const [suffix, count] = line.trim().split(":");
      return suffix === rest && Number(count) > 0;
    });
  } catch {
    return false;
  }
};
