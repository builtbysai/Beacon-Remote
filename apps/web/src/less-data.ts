/**
 * ADR 0110: whether this browser asks computers for a picture that uses less data. By itself on mobile data or where the
 * browser saves data; what the person chose counts until the line changes kind. Kept in this browser only.
 */
type Line = EventTarget & { saveData?: boolean; type?: string };
const KEY = "beacon-remote:less-data";

const line = (): Line | undefined =>
  (globalThis.navigator as (Navigator & { connection?: Line }) | undefined)
    ?.connection;

/** Browsers without the Network Information API (Safari, Firefox) say nothing: then only the person's choice counts. */
export function limitedLine(now: Line | undefined = line()): boolean {
  return now?.saveData === true || now?.type === "cellular";
}

export function usesLessData(limited = limitedLine()): boolean {
  try {
    const chosen: unknown = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (chosen && typeof chosen === "object") {
      const { on, limited: then } = chosen as Record<string, unknown>;
      if (typeof on === "boolean" && then === limited) return on;
    }
  } catch {
    // Storage blocked or changed by hand: as if nothing was chosen.
  }
  return limited;
}

export function chooseLessData(on: boolean, limited = limitedLine()) {
  try {
    localStorage.setItem(KEY, JSON.stringify({ on, limited }));
  } catch {
    // Storage full or blocked: it counts for this connection only.
  }
}

export function watchLine(changed: () => void): () => void {
  const now = line();
  now?.addEventListener?.("change", changed);
  return () => now?.removeEventListener?.("change", changed);
}
