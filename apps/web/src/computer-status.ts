// Windows is running with someone signed in, but the Beacon Remote app there is not connected: it lost its network
// moments ago, or it is not running or was told to go offline. "Starting" would promise something nobody knows.
export const RECONNECT_WINDOW_MS = 3 * 60_000;

export function hostReturning(
  lastSeenAt: string | null | undefined,
  now = Date.now(),
): boolean {
  if (!lastSeenAt) return false;
  const seen = Date.parse(lastSeenAt);
  return Number.isFinite(seen) && now - seen <= RECONNECT_WINDOW_MS;
}

export function startingLabel(
  lastSeenAt: string | null | undefined,
  now = Date.now(),
): string {
  return hostReturning(lastSeenAt, now) ? "Reconnecting…" : "App not connected";
}
