import { signinAuthorityState } from "@beacon-remote/protocol";
import { api, ApiError } from "./api.js";

const pause = (ms: number, signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });

const REASK_MS = 6000;

/**
 * Brings a locked computer's password prompt up (asking while the endpoint is on the lock-screen picture, again every few seconds if it stays) and
 * resolves true when the sign-in screen can be opened. False when the computer is signed in, unreachable or the
 * prompt did not come up in time.
 *
 * settleMs: right after the console changes (Switch user, a sign-out) the computer still reports the desktop that
 * just went away for a few seconds; a reconnect passes a settle time so "signed in, nothing to open" is believed
 * only once it has lasted that long.
 */
export async function wakeSignIn(
  machineId: string,
  signal: AbortSignal,
  timeoutMs = 20_000,
  settleMs = 0,
): Promise<boolean> {
  const started = Date.now();
  const deadline = started + timeoutMs;
  // When the next ask may go: at once, then again every few seconds while the picture is still up (a press can be
  // spent waking a dimmed screen).
  let nextAsk = 0;
  while (Date.now() < deadline && !signal.aborted) {
    let raw: unknown;
    try {
      raw = await api<unknown>(
        `machines/${machineId}/signin-authority`,
        undefined,
        AbortSignal.any([signal, AbortSignal.timeout(3000)]),
      );
    } catch (error) {
      // Revoked, removed or signed out: an answer, not a passing fault, and waiting does not change it.
      if (
        error instanceof ApiError &&
        (error.status === 404 || error.status === 401)
      )
        return false;
      raw = null;
    }
    const state = signinAuthorityState.safeParse(raw);
    if (state.success) {
      // Signed in: only the one path (a worker on the owner's desktop, stage 3) can still answer here.
      // Another account on the console: nothing here to open.
      // A person the owner allowed waits while the owner is connected (ADR 0097).
      if (
        !state.data.enabled ||
        state.data.state === "other-user" ||
        state.data.ownerFirst ||
        // Open on another of the person's devices (ADR 0120): only their own word changes that.
        state.data.elsewhere
      )
        return false;
      if (
        state.data.state === "signed-in" &&
        !state.data.wakeable &&
        !state.data.connectable &&
        Date.now() - started >= settleMs
      )
        return false;
      if (state.data.endpointReady && state.data.connectable) return true;
      if (Date.now() >= nextAsk && state.data.wakeable) {
        try {
          await api(`machines/${machineId}/signin-wake`, {}, signal);
          nextAsk = Date.now() + REASK_MS;
        } catch {
          // Looked at again on the next pass.
        }
      }
    }
    // Half a second: the prompt and its worker are usually ready a second or two after the ask.
    await pause(500, signal);
  }
  return false;
}
