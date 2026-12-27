import assert from "node:assert/strict";
import { test } from "node:test";
import { RealTouch } from "../src/real-touch.js";
import { signInInput } from "../src/signin-input.js";

test("each change sends every finger, with stable ids", () => {
  const touch = new RealTouch();
  assert.deepEqual(touch.handle("down", 41, { x: 10, y: 20 }, { x: 0, y: 0 }), [
    { id: 0, x: 10, y: 20, phase: "down" },
  ]);
  assert.deepEqual(touch.handle("down", 42, { x: 50, y: 60 }, { x: 0, y: 0 }), [
    { id: 0, x: 10, y: 20, phase: "move" },
    { id: 1, x: 50, y: 60, phase: "down" },
  ]);
  assert.deepEqual(touch.handle("move", 41, { x: 11, y: 21 }, { x: 9, y: 0 }), [
    { id: 0, x: 11, y: 21, phase: "move" },
    { id: 1, x: 50, y: 60, phase: "move" },
  ]);
  assert.equal(
    touch.handle("move", 41, { x: 11, y: 21 }, { x: 9, y: 0 }),
    null,
    "no change",
  );
  // Lifting the first frees id 0 for the next finger.
  assert.deepEqual(touch.handle("up", 41, null, { x: 0, y: 0 }), [
    { id: 0, x: 11, y: 21, phase: "up" },
    { id: 1, x: 50, y: 60, phase: "move" },
  ]);
  assert.deepEqual(touch.handle("down", 43, { x: 1, y: 2 }, { x: 0, y: 0 }), [
    { id: 1, x: 50, y: 60, phase: "move" },
    { id: 0, x: 1, y: 2, phase: "down" },
  ]);
  assert.equal(
    touch.handle("move", 99, { x: 1, y: 1 }, { x: 0, y: 0 }),
    null,
    "unknown finger",
  );
});

test("a finger held still can be sent again", () => {
  const touch = new RealTouch();
  assert.equal(touch.held(), null);
  touch.handle("down", 41, { x: 10, y: 20 }, { x: 0, y: 0 });
  assert.deepEqual(touch.held(), [{ id: 0, x: 10, y: 20, phase: "move" }]);
  touch.handle("up", 41, null, { x: 0, y: 0 });
  assert.equal(touch.held(), null);
});

test("an eleventh finger is ignored", () => {
  const touch = new RealTouch();
  for (let finger = 0; finger < 10; finger++)
    assert.ok(
      touch.handle("down", finger, { x: finger, y: finger }, { x: 0, y: 0 }),
    );
  assert.equal(touch.handle("down", 10, { x: 0, y: 0 }, { x: 0, y: 0 }), null);
});

test("a touch frame is accepted as sign-in input", () => {
  const body = signInInput(
    {
      leaseId: "11111111-1111-4111-8111-111111111111",
      instanceId: "22222222-2222-4222-8222-222222222222",
      consoleSessionId: 1,
      live: () => true,
    },
    1,
    {
      type: "touch",
      displayId: "display-1",
      contacts: [{ id: 0, x: 1, y: 2, phase: "down" }],
    },
  );
  assert.equal(JSON.parse(body).input.type, "touch");
});

test("a latency ping is accepted as sign-in input and nothing else rides on it", () => {
  const scope = {
    leaseId: "11111111-1111-4111-8111-111111111111",
    instanceId: "22222222-2222-4222-8222-222222222222",
    consoleSessionId: 1,
    live: () => true,
  };
  assert.equal(
    JSON.parse(signInInput(scope, 1, { type: "latency_ping", id: 3 })).input.id,
    3,
  );
  assert.throws(() =>
    signInInput(scope, 2, { type: "latency_ping", id: 3, extra: true }),
  );
  assert.throws(() => signInInput(scope, 3, { type: "latency_ping", id: 0 }));
});

test("pen steps always follow from where the pen is", async () => {
  const { PenTracker } = await import("../src/real-touch.js");
  const tracker = new PenTracker();
  const sample = {
    x: 5,
    y: 6,
    pressure: 0.5,
    tiltX: 100,
    tiltY: -10,
    barrel: false,
    eraser: false,
  };
  const phases = (steps: { phase: string }[]) => steps.map((s) => s.phase);
  assert.deepEqual(phases(tracker.handle("move", false, sample)), ["hover"]);
  const down = tracker.handle("down", true, sample);
  assert.deepEqual(phases(down), ["down"]);
  assert.equal(down[0]?.pressure, 512);
  assert.equal(down[0]?.tiltX, 90, "tilt kept within Windows' range");
  assert.deepEqual(phases(tracker.handle("move", true, sample)), ["move"]);
  // A hover while touching (a lost pointerup) lifts first.
  assert.deepEqual(phases(tracker.handle("move", false, sample)), [
    "up",
    "hover",
  ]);
  // Leaving while touching lifts, then leaves; leaving again sends nothing.
  tracker.handle("down", true, sample);
  assert.deepEqual(phases(tracker.handle("leave", false, sample)), [
    "up",
    "leave",
  ]);
  assert.deepEqual(tracker.handle("leave", false, sample), []);
  // A touch with no down seen (out of range before) goes down first.
  assert.deepEqual(phases(tracker.handle("move", true, sample)), ["down"]);
});

test("the window list is taken only for this lease and within its bounds", async () => {
  const { signInWindows } = await import("../src/signin-input.js");
  const scope = {
    leaseId: "11111111-1111-4111-8111-111111111111",
    instanceId: "22222222-2222-4222-8222-222222222222",
    consoleSessionId: 1,
  };
  const message = (overrides: Record<string, unknown>) =>
    JSON.stringify({
      type: "windows",
      version: 1,
      scope: "windows:sign-in",
      ...scope,
      windows: [{ id: 1234, title: "Notes" }],
      ...overrides,
    });
  assert.deepEqual(signInWindows(message({}), scope), [
    { id: 1234, title: "Notes" },
  ]);
  assert.equal(
    signInWindows(
      message({ leaseId: "33333333-3333-4333-8333-333333333333" }),
      scope,
    ),
    null,
  );
  assert.equal(
    signInWindows(
      message({
        windows: Array.from({ length: 41 }, (_, i) => ({
          id: i + 1,
          title: "x",
        })),
      }),
      scope,
    ),
    null,
  );
  assert.equal(signInWindows(message({ extra: true }), scope), null);
});

test("a tapping finger that wobbles stays where it touched, so Windows sees a tap", () => {
  const touch = new RealTouch();
  touch.handle("down", 1, { x: 100, y: 100 }, { x: 50, y: 50 });
  assert.equal(
    touch.handle("move", 1, { x: 120, y: 100 }, { x: 55, y: 50 }),
    null,
  );
  assert.deepEqual(touch.handle("up", 1, null, { x: 55, y: 50 }), [
    { id: 0, x: 100, y: 100, phase: "up" },
  ]);
  touch.handle("down", 1, { x: 100, y: 100 }, { x: 50, y: 50 });
  assert.equal(
    touch.handle("move", 1, { x: 140, y: 100 }, { x: 60, y: 50 })?.[0]?.x,
    140,
  );
});
