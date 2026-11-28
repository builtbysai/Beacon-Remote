import {
  signinAuthorityState,
  signinHandoffStatus,
  signinDesktopGrant,
  type Machine,
  type SignInContext,
} from "@beacon-remote/protocol";
import { api, ApiError } from "./api.js";
import type { ViewGrant } from "./LiveView.js";

export type HandoffIO = {
  request: (
    path: string,
    body: unknown,
    signal: AbortSignal,
  ) => Promise<unknown>;
  now: () => number;
  wait: (signal: AbortSignal, milliseconds?: number) => Promise<void>;
};
const defaults: HandoffIO = {
  request: (path, body, signal) => api(path, body, signal),
  now: () => performance.now(),
  wait: (signal, milliseconds = 500) =>
    new Promise((resolve, reject) => {
      const abort = () => {
        clearTimeout(timer);
        reject(signal.reason);
      };
      const timer = setTimeout(() => {
        signal.removeEventListener("abort", abort);
        resolve();
      }, milliseconds);
      signal.addEventListener("abort", abort, { once: true });
      if (signal.aborted) abort();
    }),
};
/** Whether the computer reports a signed-in console now (its own sign-in state, not a guess from timing). */
export async function signedIn(machine: string, io = defaults) {
  try {
    const state = signinAuthorityState.safeParse(
      await io.request(
        `machines/${machine}/signin-authority`,
        undefined,
        AbortSignal.timeout(3000),
      ),
    );
    return state.success && state.data.state === "signed-in";
  } catch {
    return false;
  }
}

/**
 * The ordinary trusted desktop session after Windows signed in, for when the sign-in service could not hand its own
 * connection over. Observe presence while Windows starts the host, then ask for a fresh policy grant.
 */
export async function desktopAfterSignIn(
  machine: string,
  signal: AbortSignal,
  io = defaults,
  windowMs = 120_000,
): Promise<ViewGrant> {
  const deadline = io.now() + windowMs;
  let nextAdmission = 0;
  while (io.now() < deadline) {
    signal.throwIfAborted();
    let grant: unknown;
    try {
      const { machines } = (await io.request(
        "machines",
        undefined,
        AbortSignal.any([signal, AbortSignal.timeout(5000)]),
      )) as { machines: Machine[] };
      signal.throwIfAborted();
      const host = machines.find((entry) => entry.id === machine);
      if (
        !host ||
        host.revokedAt ||
        host.uninstallPending ||
        host.uninstalledAt ||
        host.accessMode !== "trusted" ||
        !host.allowControl
      )
        throw new ApiError(403);
      if (host.online && io.now() >= nextAdmission && io.now() < deadline) {
        // The session endpoint allows four requests per minute. A host may
        // disappear again between presence and admission.
        nextAdmission = io.now() + 16_000;
        grant = await io.request(
          `machines/${machine}/sessions`,
          {
            source: "desktop",
            capability: "desktop:control",
            requirePolicy: true,
          },
          AbortSignal.any([signal, AbortSignal.timeout(5000)]),
        );
      }
    } catch (error) {
      signal.throwIfAborted();
      if (
        error instanceof ApiError &&
        error.status !== 404 &&
        error.status !== 408 &&
        error.status !== 409 &&
        error.status !== 429 &&
        error.status < 500
      )
        throw error;
      await io.wait(signal, 1500);
      continue;
    }
    if (grant === undefined) {
      await io.wait(signal, 1500);
      continue;
    }
    const parsed = signinDesktopGrant.safeParse(grant);
    if (parsed.success && !signal.aborted && io.now() < deadline)
      return parsed.data;
    if (
      grant &&
      typeof grant === "object" &&
      "id" in grant &&
      typeof grant.id === "string" &&
      /^[0-9a-f-]{36}$/i.test(grant.id)
    )
      await io
        .request(`sessions/${grant.id}/stop`, {}, AbortSignal.timeout(3000))
        .catch(() => {});
    signal.throwIfAborted();
    if (io.now() < deadline) throw new Error("Unexpected desktop grant");
  }
  signal.throwIfAborted();
  throw new Error("The Windows desktop did not come online in time.");
}

export async function cancelSignInHandoff(
  lease: string,
  desktop?: string,
  io = defaults,
) {
  await Promise.allSettled([
    io.request(`signin/leases/${lease}/stop`, {}, AbortSignal.timeout(3000)),
    ...(desktop
      ? [io.request(`sessions/${desktop}/stop`, {}, AbortSignal.timeout(3000))]
      : []),
  ]);
}
export async function handoffDesktop(
  machine: string,
  scope: SignInContext,
  signal: AbortSignal,
  notice: (text: string) => void,
  io = defaults,
): Promise<ViewGrant> {
  const started = io.now();
  let desktop: string | undefined;
  const current = () => {
    signal.throwIfAborted();
    if (io.now() < started || io.now() >= started + 30000)
      throw new Error("Desktop handoff timed out");
  };
  try {
    notice("Reconnecting to Windows…");
    while (true) {
      current();
      const raw = await io.request(
        `signin/leases/${scope.leaseId}/handoff`,
        undefined,
        AbortSignal.any([signal, AbortSignal.timeout(3000)]),
      );
      current();
      const state = signinHandoffStatus.parse(raw);
      if (state.state === "pending") {
        await io.wait(signal);
        continue;
      }
      if (
        state.machineId !== machine ||
        state.leaseId !== scope.leaseId ||
        state.instanceId !== scope.instanceId ||
        state.consoleSessionId !== scope.consoleSessionId ||
        state.hostContext.consoleSessionId !== scope.consoleSessionId
      )
        throw new Error("Desktop handoff context changed");
      notice("Opening your desktop…");
      const issued = await io.request(
        `machines/${machine}/sessions`,
        {
          source: "desktop",
          capability: "desktop:control",
          requirePolicy: true,
          hostContext: state.hostContext,
          signinLeaseId: scope.leaseId,
        },
        AbortSignal.any([signal, AbortSignal.timeout(3000)]),
      );
      if (
        issued &&
        typeof issued === "object" &&
        "id" in issued &&
        typeof issued.id === "string" &&
        /^[0-9a-f-]{36}$/i.test(issued.id)
      )
        desktop = issued.id;
      const grant = signinDesktopGrant.parse(issued);
      current();
      return grant;
    }
  } catch (error) {
    await cancelSignInHandoff(scope.leaseId, desktop, io);
    throw error;
  }
}
