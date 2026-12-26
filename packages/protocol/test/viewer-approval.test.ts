import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { approvalBytes, signApproval } from "../src/peer-identity.js";

const published = JSON.parse(
  readFileSync(
    new URL("../test-vectors/viewer-approval-v1.json", import.meta.url),
    "utf8",
  ),
);

// Public values are published as hex, like the other vectors.
const url = (hex: string) => Buffer.from(hex, "hex").toString("base64url");
const vector = {
  approver: url(published.approverPublicHex),
  approval: {
    endpointKey: url(published.endpointPublicHex),
    viewerKey: url(published.viewerPublicHex),
    issuedAtMs: published.issuedAtMs as number,
  },
};

test("an approval signs the same bytes as the computer checks", async () => {
  assert.equal(
    new TextDecoder().decode(approvalBytes(vector.approval)),
    published.approvalText
      .replace("{endpoint}", vector.approval.endpointKey)
      .replace("{viewer}", vector.approval.viewerKey),
  );
  const key = await crypto.subtle.importKey(
    "jwk",
    {
      kty: "OKP",
      crv: "Ed25519",
      x: vector.approver,
      d: Buffer.from(published.approverSeedHex, "hex").toString("base64url"),
    },
    "Ed25519",
    false,
    ["sign"],
  );
  assert.equal(await signApproval(key, vector.approval), published.signature);
});

test("an approval cannot carry a line break or a malformed key", () => {
  for (const change of [
    { endpointKey: `${vector.approval.endpointKey}\nkey:x` },
    { viewerKey: vector.approval.viewerKey.slice(1) },
    { issuedAtMs: 0 },
  ])
    assert.throws(() => approvalBytes({ ...vector.approval, ...change }));
});
