import assert from "node:assert/strict";
import { test } from "node:test";
import { gaze } from "../src/LiveCharacter.js";

test("the character looks toward a point and never past the edge of its screen", () => {
  const from = { x: 100, y: 100 };
  assert.deepEqual(gaze(from, from), { x: 0, y: 0 });
  const right = gaze(from, { x: 5000, y: 100 });
  assert.ok(right.x > 0.9 && right.x < 1 && right.y === 0);
  const up = gaze(from, { x: 100, y: 0 });
  assert.ok(up.y < 0 && up.y > -1);
  assert.ok(Math.abs(gaze(from, { x: 110, y: 100 }).x) < 0.1);
});
