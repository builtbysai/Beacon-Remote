import assert from "node:assert/strict";
import { test } from "node:test";
import { pairCodeFromHash, parsePairRequest } from "../src/pair-request.js";

test("only a well-formed code in the address starts a pairing question", () => {
  assert.equal(pairCodeFromHash("#pair=AB3K-9PQ2"), "AB3K-9PQ2");
  for (const hash of ["", "#computers", "#pair=", "#pair=<b>", "#pair=AB3K"])
    assert.equal(pairCodeFromHash(hash), null, hash);
});

test("a kept request lasts ten minutes at most and a damaged one is ignored", () => {
  const now = 1_000_000;
  const kept = (value: unknown) => parsePairRequest(JSON.stringify(value), now);
  const code = "AB3K-9PQ2";
  assert.equal(kept({ code, expires: now + 1000 })?.code, code);
  assert.equal(kept({ code, expires: now }), null);
  assert.equal(kept({ code, expires: now + 86_400_000 }), null);
  assert.equal(kept({ code: "x", expires: now + 1000 }), null);
  assert.equal(parsePairRequest("{", now), null);
  assert.equal(parsePairRequest(null, now), null);
});
