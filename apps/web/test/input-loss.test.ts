import assert from "node:assert/strict";
import { test } from "node:test";
import { inputLossRecovers } from "../src/input-loss.js";

test("a closed input channel resumes a resumable session, a broken one ends it", () => {
  assert.equal(inputLossRecovers("input-closed", true, [], 0), true);
  assert.equal(inputLossRecovers("input-error", true, [], 0), true);
  assert.equal(inputLossRecovers("input-closed", false, [], 0), false);
  assert.equal(inputLossRecovers("input-message", true, [], 0), false);
  assert.equal(inputLossRecovers(undefined, true, [], 0), false);
});

test("a channel that keeps closing ends the session", () => {
  const losses: number[] = [];
  for (const at of [0, 1_000, 2_000])
    assert.equal(inputLossRecovers("input-closed", true, losses, at), true);
  assert.equal(inputLossRecovers("input-closed", true, losses, 3_000), false);
  assert.equal(inputLossRecovers("input-closed", true, losses, 70_000), true);
});
