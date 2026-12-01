import assert from "node:assert/strict";
import { test } from "node:test";
import { FrameGate } from "../src/direct-video.js";

test("decoding starts at a keyframe and follows each frame after it", () => {
  const gate = new FrameGate();
  assert.equal(gate.accept(false, 1), false, "a delta before any keyframe");
  assert.equal(gate.accept(true, 2), true);
  assert.equal(gate.accept(false, 3), true);
  assert.equal(gate.accept(false, 4), true);
  assert.equal(gate.accept(false, 4), false, "a repeated frame");
});

test("a lost frame stops decoding until the next keyframe", () => {
  const gate = new FrameGate();
  gate.accept(true, 10);
  gate.accept(false, 11);
  assert.equal(gate.accept(false, 13), false, "frame 12 never arrived");
  assert.equal(gate.accept(false, 14), false, "still waiting for a keyframe");
  assert.equal(gate.accept(true, 15), true);
  assert.equal(gate.accept(false, 16), true);
});

test("without frame numbers every frame after a keyframe is decoded", () => {
  const gate = new FrameGate();
  assert.equal(gate.accept(false, undefined), false);
  assert.equal(gate.accept(true, undefined), true);
  assert.equal(gate.accept(false, undefined), true);
});
