import assert from "node:assert/strict";
import { test } from "node:test";
import {
  LEAD_SECONDS,
  MAX_BEHIND_SECONDS,
  nextStart,
} from "../src/sound-player.js";

test("sound plays back to back, starts a little ahead, and skips ahead rather than play late", () => {
  // Nothing queued: start a little ahead of now.
  assert.equal(nextStart(10, 0), 10 + LEAD_SECONDS);
  // Queued just ahead: carry on straight after it.
  assert.equal(nextStart(10, 10.05), 10.05);
  // Fallen behind (queue already played): start again a little ahead.
  assert.equal(nextStart(10, 9.9), 10 + LEAD_SECONDS);
  // Too much queued: start again rather than play late.
  assert.equal(
    nextStart(10, 10 + MAX_BEHIND_SECONDS + 0.01),
    10 + LEAD_SECONDS,
  );
});
