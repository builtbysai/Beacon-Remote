/**
 * Where the person was on a page, kept for this tab only: the settings section, the activity filter, the device search.
 * A reload or a new version of the site opens the page as it was left. Never a password, a code or anything secret.
 */
type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;

const prefix = "beacon-remote:place:";

function store(): Store | null {
  try {
    return globalThis.sessionStorage ?? null;
  } catch {
    return null;
  }
}

/** The kept choice when it is still one of the allowed ones, otherwise the fallback. */
export function readChoice<T extends string>(
  key: string,
  allowed: readonly T[],
  fallback: T,
  from: Store | null = store(),
): T {
  try {
    const kept = from?.getItem(prefix + key);
    return allowed.includes(kept as T) ? (kept as T) : fallback;
  } catch {
    return fallback;
  }
}

/** Free text, such as a search, cut to a sane length. */
export function readText(
  key: string,
  max = 200,
  from: Store | null = store(),
): string {
  try {
    return (from?.getItem(prefix + key) ?? "").slice(0, max);
  } catch {
    return "";
  }
}

export function keep(key: string, value: string, to: Store | null = store()) {
  try {
    if (value) to?.setItem(prefix + key, value);
    else to?.removeItem(prefix + key);
  } catch {
    // Storage full or blocked: the page opens as new next time.
  }
}

/** The folder of this computer's shared folder that was open last in this tab, if any. */
export function keptFolder(
  place: string | undefined,
  from: Store | null = store(),
): string[] {
  if (!place) return [];
  try {
    const kept: unknown = JSON.parse(
      readText(`files:${place}`, 4000, from) || "[]",
    );
    return Array.isArray(kept) &&
      kept.length <= 64 &&
      kept.every(
        (part) =>
          typeof part === "string" &&
          part.length > 0 &&
          part !== "." &&
          part !== ".." &&
          !/[\\/]/.test(part),
      )
      ? kept
      : [];
  } catch {
    return [];
  }
}
