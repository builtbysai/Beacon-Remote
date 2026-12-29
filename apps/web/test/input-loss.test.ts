import assert from "node:assert/strict";
import { test } from "node:test";
import { inputLossRecovers } from "../src/input-loss.js";

test("a closed input channel resumes a resumable session, a broken one ends it", () => {
  assert.equal(inputLossRecovers("input-closed", true, [], 0, 0), true);
  assert.equal(inputLossRecovers("input-error", true, [], 0, 0), true);
  assert.equal(inputLossRecovers("input-closed", false, [], 0, 0), false);
  assert.equal(inputLossRecovers("input-message", true, [], 0, 0), false);
  assert.equal(inputLossRecovers(undefined, true, [], 0, 0), false);
});

test("a channel that closes right after opening, again and again, ends the session", () => {
  const losses: number[] = [];
  for (let at = 0; at < 6_000; at += 1_000)
    assert.equal(
      inputLossRecovers("input-closed", true, losses, at, 300),
      true,
    );
  assert.equal(
    inputLossRecovers("input-closed", true, losses, 6_000, 300),
    false,
  );
  assert.equal(
    inputLossRecovers("input-closed", true, losses, 70_000, 300),
    true,
  );
});

test("a network that drops every few seconds never ends the session", () => {
  const losses: number[] = [];
  for (let at = 0; at < 120_000; at += 6_000)
    for (const worked of [6_000, 0, 200])
      assert.equal(
        inputLossRecovers("input-closed", true, losses, at, worked),
        true,
      );
});
