import {
  checkPin,
  fromBase64url,
  keyFingerprint,
  verifyHostProof,
  verifySignInProof,
  type ChainProblem,
  type HostProof,
  type PinStore,
  type SignInEndpointBinding,
} from "@beacon-remote/protocol";

// The viewer's side of peer authentication (ADR 0061). Given an offer and the proof a host sent beside it, this says
// whether the offer really came from the computer whose key this browser pinned. A wrong proof is always refused and a
// changed key waits for the person. An unattended Windows connection (`judgeSignInOffer`) must always be proven; an
// approved one from a host that sends no proof goes ahead with a notice, unless strict mode is on.

export type IdentityVerdict =
  /** The proof checks out against the pinned key. `firstUse` means this browser had not seen the computer before. */
  | { state: "verified"; code: string; firstUse: boolean }
  /** The host sent no proof (an older host). */
  | { state: "unsigned" }
  /** The server did not give a key to pin, so there is nothing to check against. */
  | { state: "no-key" }
  /** The computer's key is not the one pinned for it. Never accepted silently. */
  | { state: "changed"; code: string; pinned: string }
  /** A proof was sent and did not verify. */
  | { state: "failed"; problem: string }
  /**
   * A computer this browser has pinned (so its host signed before) arrived without a proof or without a key. A
   * legitimate signing host does not stop signing, so this is treated as a downgrade, not as an older host.
   */
  | { state: "unproven"; pinned: string };

type Known = {
  store: PinStore;
  machineId: string;
  /** The key the server lists for this computer, URL-safe base64. */
  identityKey: string | undefined;
};
type Check = (
  machineKey: Uint8Array,
) => Promise<{ ok: true } | { ok: false; problem: ChainProblem }>;

export async function judgeOffer(
  input: Known & {
    sessionId: string;
    generation: number;
    sdp: string;
    proof: HostProof | undefined;
    nowMs: number;
  },
): Promise<IdentityVerdict> {
  const { proof } = input;
  return judge(
    input,
    proof &&
      ((machineKey) =>
        verifyHostProof({
          machineKey,
          sessionId: input.sessionId,
          generation: input.generation,
          sdp: input.sdp,
          proof,
          nowMs: input.nowMs,
        })),
  );
}

/** The same for an unattended connection, whose proof hangs from the sign-in service's key (`verifySignInProof`). */
export async function judgeSignInOffer(
  input: Known & {
    leaseId: string;
    sdp: string;
    binding: SignInEndpointBinding | undefined;
    proof: HostProof | undefined;
    nowMs: number;
  },
): Promise<IdentityVerdict> {
  const { binding, proof } = input;
  return judge(
    input,
    binding &&
      proof &&
      ((machineKey) =>
        verifySignInProof({
          machineKey,
          machineId: input.machineId,
          binding,
          leaseId: input.leaseId,
          sdp: input.sdp,
          proof,
          nowMs: input.nowMs,
        })),
  );
}

async function judge(
  input: Known,
  check: Check | undefined,
): Promise<IdentityVerdict> {
  const pinned = input.store.get(input.machineId);
  // Stripping the proof (or the listed key) must not turn a known, signing computer into an "older host".
  if (!check)
    return pinned !== undefined
      ? { state: "unproven", pinned }
      : { state: "unsigned" };
  const key = input.identityKey ? fromBase64url(input.identityKey) : null;
  if (!key || key.length !== 32)
    return pinned !== undefined
      ? { state: "unproven", pinned }
      : { state: "no-key" };
  const code = await keyFingerprint(key);
  // The proof is checked before the pin, so a forged proof under a new key is refused outright and is never offered
  // to the person as "Trust the new key". A pinned key that differs is reported and never replaced here; a first key
  // is remembered only once its proof has checked out.
  const result = await check(key);
  if (!result.ok) return { state: "failed", problem: result.problem };
  if (pinned !== undefined && pinned !== code)
    return { state: "changed", code, pinned };
  const firstUse =
    checkPin(input.store, input.machineId, code).state === "first-use";
  return { state: "verified", code, firstUse };
}

/**
 * The person's explicit decision to accept a changed key after comparing the code with the one in the host window.
 * Only a "changed" verdict can be accepted, and only the key that verdict carries; nothing else ever replaces a pin.
 */
export function trustChangedKey(
  store: PinStore,
  machineId: string,
  verdict: IdentityVerdict,
): boolean {
  if (verdict.state !== "changed") return false;
  store.set(machineId, verdict.code);
  return true;
}

const PINS = "beacon-remote-computer-keys";
const STRICT = "beacon-remote-strict-identity";

// Pins that storage would not take, kept for the rest of the page's life and shared by every store it opens.
const pageMemory = new Map<string, string>();

/** Pins kept in this browser (only key codes, never a secret). Works without storage by remembering for the page. */
export function browserPinStore(
  storage: Storage | undefined = safeStorage(),
  memory: Map<string, string> = pageMemory,
): PinStore {
  const read = (): Record<string, string> => {
    try {
      const parsed = JSON.parse(storage?.getItem(PINS) ?? "{}");
      return parsed && typeof parsed === "object" && !Array.isArray(parsed)
        ? parsed
        : {};
    } catch {
      return {};
    }
  };
  return {
    // A pin that storage refused is still the pin: it is looked for in the page's memory too.
    get: (machineId) =>
      (storage ? read()[machineId] : undefined) ?? memory.get(machineId),
    set: (machineId, code) => {
      if (!storage) return void memory.set(machineId, code);
      try {
        storage.setItem(PINS, JSON.stringify({ ...read(), [machineId]: code }));
      } catch {
        memory.set(machineId, code);
      }
    },
  };
}

/** Strict mode refuses anything but a verified computer. Off by default until the hosts all sign. */
export function strictIdentity(
  storage: Storage | undefined = safeStorage(),
): boolean {
  try {
    return storage?.getItem(STRICT) === "1";
  } catch {
    return false;
  }
}

/** Turns strict mode on or off for this browser. Returns whether the choice could be kept. */
export function setStrictIdentity(
  on: boolean,
  storage: Storage | undefined = safeStorage(),
): boolean {
  try {
    if (!storage) return false;
    if (on) storage.setItem(STRICT, "1");
    else storage.removeItem(STRICT);
    return true;
  } catch {
    return false;
  }
}

function safeStorage(): Storage | undefined {
  try {
    return typeof localStorage === "undefined" ? undefined : localStorage;
  } catch {
    return undefined;
  }
}

/** The words shown to the person for a verdict, or null when nothing needs saying. */
export function identityNotice(verdict: IdentityVerdict): string | null {
  switch (verdict.state) {
    case "verified":
      // Checked and as expected: nothing to say. The key is among the session's details.
      return null;
    case "unsigned":
      return "This computer's app does not prove who it is yet. Update it for the strongest protection.";
    case "no-key":
      return "The server gave no identity key for this computer, so it could not be checked.";
    case "changed":
      return `This computer's identity key changed (was ${verdict.pinned}, now ${verdict.code}). Check the code in the Beacon Remote window on the computer before you trust this connection.`;
    case "failed":
      if (verdict.problem === "unsupported")
        return "This browser is too old to check who the computer is. Update the browser and connect again.";
      return "This computer could not prove who it is. The connection may not be from the computer you chose.";
    case "unproven":
      return `This computer proved its identity (key ${verdict.pinned}) before but did not this time. The connection may not be from the computer you chose.`;
  }
}

/**
 * Whether an offer may be answered (ADR 0061, review R06). A proof that is present but does not verify is refused
 * before anything is answered, since no legitimate host sends one; a known computer presenting another key is held
 * until the person chooses; older hosts without a proof connect with a notice unless strict mode is on.
 */
export function admission(
  verdict: IdentityVerdict,
  strict: boolean,
): "admit" | "hold" | "refuse" {
  switch (verdict.state) {
    case "verified":
      return "admit";
    case "failed":
    case "unproven":
      return "refuse";
    case "changed":
      return "hold";
    case "unsigned":
    case "no-key":
      return strict ? "refuse" : "admit";
  }
}

/** What an unattended connection that was not admitted says. Nothing was shown or sent. */
export function signInRefusal(verdict: IdentityVerdict): string {
  switch (verdict.state) {
    case "unsigned":
    case "unproven":
      return "This computer did not prove who it is, so nothing was shown or sent. If Beacon Remote was just updated there, open it on that computer, remove Windows sign-in access and set it up again.";
    default:
      return identityNotice(verdict) ?? "The connection ended.";
  }
}
