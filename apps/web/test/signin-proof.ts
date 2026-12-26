// The identity proof an honest computer sends with an unattended connection (ADR 0061), made with throwaway keys. Used by
// the unit tests and by the sign-in browser fixture.
import {
  generateKeyPairSync,
  randomBytes,
  randomUUID,
  sign,
  type KeyObject,
} from "node:crypto";
import {
  base64url,
  delegationBytes,
  sdpFingerprint,
  signinBindingMessage,
  statementBytes,
} from "@beacon-remote/protocol";

type KeyPair = { publicKey: KeyObject; privateKey: KeyObject };
/** The computer's own key, which this browser has not seen before. */
export const owner: KeyPair = generateKeyPairSync("ed25519");
export const raw = (key: KeyPair) =>
  new Uint8Array(
    key.publicKey.export({ format: "der", type: "spki" }).subarray(-32),
  );
export const sdp = (fingerprint = Array(32).fill("AB").join(":")) =>
  `v=0\r\na=fingerprint:sha-256 ${fingerprint}\r\n`;

const signed = (key: KeyPair, bytes: Uint8Array) =>
  base64url(sign(null, bytes, key.privateKey));

/** The proof beside an offer: `voucher` vouches for a key made for this session, and that key signs the offer. */
export function offerProof(
  sessionId: string,
  offer: string,
  voucher: KeyPair = owner,
) {
  const session = generateKeyPairSync("ed25519");
  const delegation = {
    sessionId,
    sessionKey: base64url(raw(session)),
    expiresAtMs: Date.now() + 300_000,
  };
  const statement = {
    nonce: base64url(randomBytes(16)),
    expiresAtMs: Date.now() + 30_000,
  };
  return {
    delegation: {
      ...delegation,
      signature: signed(voucher, delegationBytes(delegation)),
    },
    statement: {
      ...statement,
      signature: signed(
        session,
        statementBytes({
          sessionId,
          generation: 0,
          role: "host",
          fingerprint: sdpFingerprint(offer)!,
          ...statement,
        }),
      ),
    },
  };
}

/** The computer's key vouches for its sign-in service's, which vouches for the one that signs the offer. */
export function signInProof(
  machineId: string,
  sessionId: string,
  offer: string,
  machineKey = owner,
) {
  const service = generateKeyPairSync("ed25519");
  const bound = {
    publicKey: Buffer.from(raw(service)).toString("base64"),
    timestamp: Date.now() - 86_400_000,
    nonce: randomUUID(),
  };
  const message = signinBindingMessage({
    version: 1,
    machineId,
    ...bound,
    signature: "",
  });
  return {
    binding: {
      ...bound,
      signature: sign(
        null,
        Buffer.from(message),
        machineKey.privateKey,
      ).toString("base64"),
    },
    peer: offerProof(sessionId, offer, service),
  };
}
