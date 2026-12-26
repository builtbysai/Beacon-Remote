// A computer that asks to join an account opens this site at #pair=XXXX-XXXX (device-pairing in the backend). The
// request is kept here for its ten minutes, so it is still there after signing in, or after signing up and confirming
// the address, which happens in another tab. Nothing is approved without the person selecting Add.
const KEY = "beacon-pair-request";
const LIFETIME_MS = 10 * 60_000;

export type PairRequest = { code: string; expires: number };

/** The code in an address's fragment, or null. */
export function pairCodeFromHash(hash: string): string | null {
  const code = new URLSearchParams(hash.replace(/^#/, "")).get("pair");
  return code && /^[A-Z0-9]{4}-[A-Z0-9]{4}$/.test(code) ? code : null;
}

/** A stored request that has not run out. */
export function parsePairRequest(
  stored: string | null,
  now: number,
): PairRequest | null {
  try {
    const value = JSON.parse(stored ?? "null") as Partial<PairRequest> | null;
    return value &&
      typeof value.code === "string" &&
      pairCodeFromHash(`pair=${value.code}`) &&
      typeof value.expires === "number" &&
      value.expires > now &&
      value.expires <= now + LIFETIME_MS
      ? { code: value.code, expires: value.expires }
      : null;
  } catch {
    return null;
  }
}

/** Takes a request out of the address, where a reload or a copied link would repeat it, and returns the current one. */
export function takePairRequest(): string | null {
  const code = pairCodeFromHash(window.location.hash);
  if (code) {
    window.history.replaceState(
      null,
      "",
      `${window.location.pathname}#computers`,
    );
    try {
      localStorage.setItem(
        KEY,
        JSON.stringify({ code, expires: Date.now() + LIFETIME_MS }),
      );
    } catch {
      // Without storage it lasts as long as this page.
    }
    return code;
  }
  try {
    return (
      parsePairRequest(localStorage.getItem(KEY), Date.now())?.code ?? null
    );
  } catch {
    return null;
  }
}

export function clearPairRequest() {
  try {
    localStorage.removeItem(KEY);
  } catch {
    // Nothing was stored.
  }
}
