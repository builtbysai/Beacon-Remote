import assert from "node:assert/strict";
import { createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { removalOrderMessage, type RemovalComponent } from "../src/index.js";

// The same file is read by apps/windows-agent/src/removal.rs.
test("the server and the programs agree on what a removal order says", () => {
  const vectors = JSON.parse(
    readFileSync(
      new URL("../test-vectors/removal-order-v1.json", import.meta.url),
      "utf8",
    ),
  ) as {
    origin: string;
    component: RemovalComponent;
    machineId: string;
    componentHex: string;
    requestNonce: string;
    answer: { removal: { requestedAt: number; signature: string } };
  }[];
  const loopback = createPublicKey({
    key: Buffer.from(
      "302a300506032b6570032100" +
        "efb7d10c0cd11a042d34659e6db9d2c825a659aa068a1272dd26a8269ffe0426",
      "hex",
    ),
    format: "der",
    type: "spki",
  });
  assert.deepEqual(
    vectors.map((vector) => vector.component),
    ["host", "signin", "boot"],
  );
  for (const vector of vectors)
    assert.ok(
      verify(
        null,
        Buffer.from(
          removalOrderMessage({
            origin: vector.origin,
            component: vector.component,
            machineId: vector.machineId,
            componentKey: Buffer.from(vector.componentHex, "hex").toString(
              "base64",
            ),
            requestNonce: vector.requestNonce,
            requestedAt: vector.answer.removal.requestedAt,
          }),
        ),
        loopback,
        Buffer.from(vector.answer.removal.signature, "base64"),
      ),
    );
});
