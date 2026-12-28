import assert from "node:assert/strict";
import test from "node:test";
import { lockScreenShape } from "../src/lock-screen.js";

test("what the phone says about its lock screen is accepted only in its exact shape", () => {
  const good = {
    type: "lockscreen",
    state: "pad",
    lock: "pattern",
    message: "Wrong pattern",
  };
  assert.deepEqual(lockScreenShape(good), {
    state: "pad",
    lock: "pattern",
    message: "Wrong pattern",
  });
  assert.equal(lockScreenShape({ state: "no-pad" })?.state, "no-pad");
  for (const bad of [
    null,
    "pad",
    { ...good, state: "other" },
    { ...good, lock: "face" },
    { ...good, message: 7 },
    { ...good, message: "x".repeat(121) },
  ])
    assert.equal(lockScreenShape(bad), null);
});
