// Tells the server when this page fails (ADR 0085): what failed and where in the page's own code. Never an address with
// its secret part, a name, or anything on the screen. The server cleans it again.
const MOST_PER_PAGE = 5;
const sent = new Set<string>();

const clean = (text: string) =>
  text
    .replace(/[?#][^\s:)]*/g, "")
    .replace(/[^\s@"'<>()]+@[^\s@"'<>()]+\.[^\s@"'<>()]+/g, "<email>");

export function reportError(error: unknown, kind: "crash" | "error" = "error") {
  try {
    const failure = error instanceof Error ? error : null;
    const message = clean(
      failure ? `${failure.name}: ${failure.message}` : "Not an error object",
    ).slice(0, 300);
    const place = clean(failure?.stack ?? "").slice(0, 2000);
    if (sent.has(message) || sent.size >= MOST_PER_PAGE) return;
    sent.add(message);
    void fetch("/api/error-reports", {
      method: "POST",
      keepalive: true,
      credentials: "omit",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ source: "web", kind, build: "", message, place }),
    }).catch(() => undefined);
  } catch {
    // Reporting must never be the thing that fails.
  }
}

/** Why a connection ended by itself: one of this page's own short names for it, so they can be counted. */
export function reportEnded(cause: string) {
  void fetch("/api/error-reports", {
    method: "POST",
    keepalive: true,
    credentials: "omit",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      source: "web",
      kind: "ended",
      build: "",
      message: cause.slice(0, 100),
      place: "",
    }),
  }).catch(() => undefined);
}

/** Not failures of this page: a cancelled request, no network, a refusal the person is told about. */
const expected = (error: unknown) =>
  error instanceof Error &&
  (["AbortError", "TimeoutError", "NotAllowedError", "ApiError"].includes(
    error.name,
  ) ||
    /failed to fetch|load failed|networkerror/i.test(error.message));

export function watchForErrors() {
  window.addEventListener("error", (event) => {
    // Browser extensions run in the page too; only this site's own files count.
    if (event.error && event.filename.startsWith(window.location.origin))
      reportError(event.error);
  });
  window.addEventListener("unhandledrejection", (event) => {
    if (!expected(event.reason)) reportError(event.reason);
  });
}
