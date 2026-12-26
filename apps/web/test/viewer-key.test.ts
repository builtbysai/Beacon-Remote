import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import {
  base64url,
  keyFingerprint,
  verifyStatement,
} from "@beacon-remote/protocol";
import {
  answerProof,
  approveOn,
  browserLabel,
  type ViewerKey,
} from "../src/viewer-key.js";
import { owner, raw, sdp, signInProof } from "./signin-proof.js";

async function made(): Promise<ViewerKey & { raw: Uint8Array }> {
  const pair = (await crypto.subtle.generateKey("Ed25519", false, [
    "sign",
    "verify",
  ])) as CryptoKeyPair;
  const bytes = new Uint8Array(
    await crypto.subtle.exportKey("raw", pair.publicKey),
  );
  return {
    raw: bytes,
    key: base64url(bytes),
    code: await keyFingerprint(bytes),
    sign: pair.privateKey,
  };
}

test("an answer is signed for one connection, one offer and one fingerprint", async () => {
  const viewer = await made();
  const lease = randomUUID();
  const nonce = "q83vEjRWeJA3tbfQ-_kLmA";
  const proof = await answerProof(viewer, lease, nonce, sdp());
  const statement = {
    sessionId: lease,
    generation: 0,
    role: "viewer" as const,
    fingerprint: `sha-256 ${Array(32).fill("AB").join(":")}`,
    nonce,
    expiresAtMs: proof.expiresAtMs,
  };
  const check = (change: object) =>
    verifyStatement(
      viewer.raw,
      { ...statement, ...change },
      proof.signature,
      Date.now(),
    );
  assert.equal(proof.key, viewer.key);
  assert.deepEqual(await check({}), { ok: true });
  for (const change of [
    { sessionId: randomUUID() },
    { nonce: "AAAAAAAAAAAAAAAAAAAAAA" },
    { role: "host" },
    { fingerprint: `sha-256 ${Array(32).fill("AC").join(":")}` },
  ])
    assert.equal((await check(change)).ok, false);
  await assert.rejects(answerProof(viewer, lease, nonce, "v=0\r\n"));
});

test("this browser approves another only on a computer it knows", async () => {
  const viewer = await made();
  const other = (await made()).key;
  const id = randomUUID();
  const { binding } = signInProof(id, randomUUID(), sdp());
  const machine = {
    id,
    name: "Fixture",
    identityKey: base64url(raw(owner)),
    binding,
    approved: [viewer.key],
  };
  const pinned = await keyFingerprint(raw(owner));
  const pins = (code?: string) => ({ get: () => code, set: () => {} });
  const approval = await approveOn(machine, viewer, other, pins(pinned));
  assert.equal(approval?.viewerKey, other);
  assert.equal(approval?.approverKey, viewer.key);
  // Never connected to, another key remembered, or a service the computer never vouched for.
  assert.equal(await approveOn(machine, viewer, other, pins()), null);
  assert.equal(await approveOn(machine, viewer, other, pins("OTHER")), null);
  const swapped = signInProof(randomUUID(), randomUUID(), sdp()).binding;
  assert.equal(
    await approveOn(
      { ...machine, binding: swapped },
      viewer,
      other,
      pins(pinned),
    ),
    null,
  );
});

test("a browser is named the way a person would name it", () => {
  for (const [agent, label] of [
    [
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0",
      "Edge on Windows",
    ],
    [
      "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
      "Safari on iPhone",
    ],
    [
      "Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
      "Chrome on Android",
    ],
    ["unknown", "Browser"],
  ])
    assert.equal(browserLabel(agent!), label);
});
