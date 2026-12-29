import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  CAMERA_HEADER,
  CAMERA_MAX_BUFFERED,
  CAMERA_MAX_PART,
  CAMERA_MAX_PARTS,
  cameraParts,
  cameraProblem,
  nextCameraFrame,
} from "../src/camera-sender.js";

const frame = { number: 7, key: true, width: 1280, height: 720, timeMs: 1000 };

test("a small camera frame is one message, laid out as the computer reads it", () => {
  // The same bytes are checked in apps/windows-session/src/camera_wire.rs.
  assert.deepEqual(
    cameraParts(frame, new Uint8Array([170, 187]))!.map((part) => [...part]),
    [[1, 1, 0, 1, 7, 0, 0, 0, 0, 5, 208, 2, 232, 3, 0, 0, 170, 187]],
  );
});

test("a large camera frame is split without losing a byte, and an oversized one is not sent", () => {
  const bytes = new Uint8Array(CAMERA_MAX_PART * 2 + 5).map((_, i) => i % 251);
  const parts = cameraParts(frame, bytes)!;
  assert.deepEqual(
    parts.map((part) => [part[2], part[3], part.length - CAMERA_HEADER]),
    [
      [0, 3, CAMERA_MAX_PART],
      [1, 3, CAMERA_MAX_PART],
      [2, 3, 5],
    ],
  );
  assert.deepEqual(
    Buffer.concat(parts.map((part) => part.subarray(CAMERA_HEADER))),
    Buffer.from(bytes),
  );
  assert.equal(
    cameraParts(frame, new Uint8Array(CAMERA_MAX_PART * CAMERA_MAX_PARTS + 1)),
    null,
  );
  assert.equal(cameraParts(frame, new Uint8Array()), null);
});

test("a slow connection drops camera frames; a keyframe goes out when asked for and every two seconds", () => {
  const calm = { buffered: 0, waiting: 0, keyWanted: false, sinceKeyMs: 100 };
  assert.equal(nextCameraFrame(calm), "delta");
  assert.equal(nextCameraFrame({ ...calm, keyWanted: true }), "key");
  assert.equal(nextCameraFrame({ ...calm, sinceKeyMs: 2000 }), "key");
  assert.equal(
    nextCameraFrame({
      ...calm,
      keyWanted: true,
      buffered: CAMERA_MAX_BUFFERED + 1,
    }),
    "drop",
  );
  assert.equal(nextCameraFrame({ ...calm, waiting: 3 }), "drop");
});

test("the site lets its own pages use the camera and the microphone, and nobody else", () => {
  const caddy = readFileSync(
    new URL("../../../infrastructure/oracle/Caddyfile", import.meta.url),
    "utf8",
  );
  assert.match(caddy, /Permissions-Policy "[^"]*camera=\(self\)/);
  assert.match(caddy, /Permissions-Policy "[^"]*microphone=\(self\)/);
});

test("the site lets a page play a recording it made", () => {
  const caddy = readFileSync(
    new URL("../../../infrastructure/oracle/Caddyfile", import.meta.url),
    "utf8",
  );
  assert.match(caddy, /Content-Security-Policy "[^"]*media-src 'self' blob:;/);
});

test("a camera that does not start says why", () => {
  const named = (name: string) => new DOMException("", name);
  assert.match(cameraProblem(named("NotAllowedError")), /blocked/);
  assert.match(cameraProblem(named("NotReadableError")), /Another app/);
  assert.match(cameraProblem(named("NotFoundError")), /No camera/);
});
