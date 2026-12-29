import {
  base64url,
  fromBase64url,
  keyFingerprint,
  sdpFingerprint,
  signApproval,
  signStatement,
  verifySignInBinding,
  type PinStore,
  type SignInEndpointBinding,
  type ViewerProofWire,
} from "@beacon-remote/protocol";
import { browserPinStore } from "./peer-trust.js";

// This browser's own key (ADR 0078). The computer lets a browser in unattended only when its key is on the computer's own
// list. The private half cannot be read out of the browser, not even by this page.

export type ViewerKey = { key: string; code: string; sign: CryptoKey };

const DATABASE = "beacon-remote-browser";
const STORE = "keys";
const NAME = "viewer";

function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open(DATABASE, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(STORE);
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(new Error("Browser storage is unavailable"));
    open.onblocked = open.onerror;
  });
}
async function stored<T>(
  mode: IDBTransactionMode,
  work: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await database();
  try {
    return await new Promise((resolve, reject) => {
      const transaction = db.transaction(STORE, mode);
      const request = work(transaction.objectStore(STORE));
      const fail = () => reject(new Error("Browser storage is unavailable"));
      transaction.oncomplete = () => resolve(request.result);
      transaction.onerror = fail;
      transaction.onabort = fail;
    });
  } finally {
    db.close();
  }
}
async function describe(pair: CryptoKeyPair): Promise<ViewerKey> {
  const raw = new Uint8Array(
    await crypto.subtle.exportKey("raw", pair.publicKey),
  );
  return {
    key: base64url(raw),
    code: await keyFingerprint(raw),
    sign: pair.privateKey,
  };
}

/** The browser has no such keys: Chrome and Edge have them since 137, Firefox since 129, Safari since 17. */
export class BrowserTooOld extends Error {}

/** This browser's key, made on first use. Two tabs that start together end up with the same one. */
export async function viewerKey(): Promise<ViewerKey> {
  const known = await stored<CryptoKeyPair | undefined>("readonly", (store) =>
    store.get(NAME),
  );
  if (known) return describe(known);
  const fresh = (await crypto.subtle
    .generateKey("Ed25519", false, ["sign", "verify"])
    .catch((failure: unknown) => {
      throw (failure as Error | null)?.name === "NotSupportedError"
        ? new BrowserTooOld()
        : failure;
    })) as CryptoKeyPair;
  try {
    await stored("readwrite", (store) => store.add(fresh, NAME));
    return describe(fresh);
  } catch {
    const other = await stored<CryptoKeyPair | undefined>("readonly", (store) =>
      store.get(NAME),
    );
    if (!other) throw new Error("Browser storage is unavailable");
    return describe(other);
  }
}
/**
 * Names this browser in a request for a session (ADR 0112): a computer that lets people in without asking does so only
 * for browsers it knows. A browser without such keys names nothing, and the person at the computer is asked.
 */
export async function namedBrowser(): Promise<{ viewerKey?: string }> {
  try {
    return { viewerKey: (await viewerKey()).key };
  } catch {
    return {};
  }
}
/** After its key was removed, a browser needs a new one, and a new approval. */
export async function forgetViewerKey(): Promise<void> {
  await stored("readwrite", (store) => store.delete(NAME));
}

/** This browser's word for its answer, bound to this connection's offer and to the fingerprint in the answer. */
export async function answerProof(
  viewer: ViewerKey,
  leaseId: string,
  offerNonce: string,
  sdp: string,
  now = Date.now(),
  generation = 0,
): Promise<ViewerProofWire> {
  const fingerprint = sdpFingerprint(sdp);
  if (!fingerprint) throw new Error("The answer has no fingerprint");
  const expiresAtMs = now + 30_000;
  return {
    key: viewer.key,
    expiresAtMs,
    signature: await signStatement(viewer.sign, {
      sessionId: leaseId,
      generation,
      role: "viewer",
      fingerprint,
      nonce: offerNonce,
      expiresAtMs,
    }),
  };
}

export type BrowserMachine = {
  id: string;
  name: string;
  /** The computer's own key as the server lists it; checked against the one this browser remembers. */
  identityKey: string;
  binding: SignInEndpointBinding;
  /** The browsers the computer last said it lets in. */
  approved: string[];
};
export type Browsers = {
  browsers: {
    id: string;
    viewerKey: string;
    label: string;
    createdAt: string;
    lastUsedAt: string;
  }[];
  machines: BrowserMachine[];
  /** Somebody else's computers this person may administer, with which of their browsers it approved (ADR 0097). */
  shared: { id: string; approved: string[] }[];
};

/**
 * Signs another browser in on one computer. Only after checking that the service named by the server really belongs to the
 * computer this browser remembers; null when it does not.
 */
export async function approveOn(
  machine: BrowserMachine,
  viewer: ViewerKey,
  otherKey: string,
  pins: PinStore = browserPinStore(),
  now = Date.now(),
) {
  const identity = fromBase64url(machine.identityKey);
  if (identity?.length !== 32) return null;
  if (pins.get(machine.id) !== (await keyFingerprint(identity))) return null;
  if (!(await verifySignInBinding(identity, machine.id, machine.binding)).ok)
    return null;
  const endpoint = Uint8Array.from(atob(machine.binding.publicKey), (c) =>
    c.charCodeAt(0),
  );
  const approval = {
    endpointKey: base64url(endpoint),
    viewerKey: otherKey,
    issuedAtMs: now,
  };
  return {
    machineId: machine.id,
    viewerKey: otherKey,
    approverKey: viewer.key,
    issuedAtMs: now,
    signature: await signApproval(viewer.sign, approval),
  };
}

/** What a person would call this browser. */
export function browserLabel(agent: string): string {
  const system = /iPhone|iPad/.test(agent)
    ? /iPad/.test(agent)
      ? "iPad"
      : "iPhone"
    : /Android/.test(agent)
      ? "Android"
      : /Windows/.test(agent)
        ? "Windows"
        : /CrOS/.test(agent)
          ? "ChromeOS"
          : /Macintosh/.test(agent)
            ? "Mac"
            : /Linux/.test(agent)
              ? "Linux"
              : "";
  const name = /Edg(?:e|A|iOS)?\//.test(agent)
    ? "Edge"
    : /OPR\//.test(agent)
      ? "Opera"
      : /Firefox\/|FxiOS/.test(agent)
        ? "Firefox"
        : /Chrome\/|CriOS/.test(agent)
          ? "Chrome"
          : /Safari\//.test(agent)
            ? "Safari"
            : "Browser";
  return system ? `${name} on ${system}` : name;
}
