import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FrameAssembler,
  GAP_WAIT_MS,
  fragment,
  parseFragment,
} from "../src/direct-video.js";

const bytes = (...values: number[]) => new Uint8Array(values);
const piece = (
  key: boolean,
  frame: number,
  index: number,
  count: number,
  ...payload: number[]
) => parseFragment(fragment(key, frame, index, count, bytes(...payload)))!;

test("a fragment is read back as written, and malformed ones are refused", () => {
  const read = parseFragment(fragment(true, 7, 1, 3, bytes(9, 8)));
  assert.deepEqual(read && { ...read, payload: [...read.payload] }, {
    key: true,
    frame: 7,
    index: 1,
    count: 3,
    payload: [9, 8],
  });
  const good = new Uint8Array(fragment(false, 1, 0, 1, bytes(1)));
  const broken = (change: (copy: Uint8Array) => void) => {
    const copy = good.slice();
    change(copy);
    return parseFragment(copy.buffer);
  };
  assert.equal(
    broken((c) => (c[0] = 0)),
    null,
    "magic",
  );
  assert.equal(
    broken((c) => (c[1] = 2)),
    null,
    "version",
  );
  assert.equal(
    broken((c) => (c[2] = 2)),
    null,
    "unknown flag",
  );
  assert.equal(
    broken((c) => (c[11] = 0)),
    null,
    "zero fragments",
  );
  assert.equal(
    broken((c) => (c[9] = 1)),
    null,
    "index past count",
  );
  assert.equal(parseFragment(good.slice(0, 12).buffer), null, "no payload");
  assert.equal(
    parseFragment(new ArrayBuffer(12 + 64 * 1024 + 1)),
    null,
    "oversize",
  );
});

test("frames come out whole and in order, starting at a keyframe", () => {
  let asked = 0;
  const assembler = new FrameAssembler(() => asked++);
  // A delta before any keyframe is useless and held back.
  assert.deepEqual(assembler.push(piece(false, 4, 0, 1, 4)), []);
  assert.deepEqual(assembler.push(piece(true, 5, 1, 2, 2)), []);
  const first = assembler.push(piece(true, 5, 0, 2, 1))!;
  assert.deepEqual(
    first.map((f) => [f.frame, f.key, [...f.data]]),
    [[5, true, [1, 2]]],
  );
  // Out of order: 7 waits for 6.
  assert.deepEqual(assembler.push(piece(false, 7, 0, 1, 7)), []);
  const next = assembler.push(piece(false, 6, 0, 1, 6))!;
  assert.deepEqual(
    next.map((f) => f.frame),
    [6, 7],
  );
  assert.equal(asked, 0);
});

test("a frame that never arrives asks for a keyframe once and restarts there", () => {
  let now = 0;
  let asked = 0;
  const assembler = new FrameAssembler(
    () => asked++,
    () => now,
  );
  assembler.push(piece(true, 1, 0, 1, 1));
  // Frame 2 is lost; 3 and 4 arrive.
  assert.deepEqual(assembler.push(piece(false, 3, 0, 1, 3)), []);
  now = GAP_WAIT_MS - 1;
  assert.deepEqual(assembler.tick(), []);
  now = GAP_WAIT_MS;
  assert.deepEqual(assembler.tick(), []);
  assert.equal(asked, 1);
  // Deltas after the loss are dropped until the keyframe.
  assert.deepEqual(assembler.push(piece(false, 4, 0, 1, 4)), []);
  assert.equal(asked, 1, "asked only once");
  const restarted = assembler.push(piece(true, 9, 0, 1, 9))!;
  assert.deepEqual(
    restarted.map((f) => f.frame),
    [9],
  );
  // A late fragment of a frame before the restart is ignored.
  assert.deepEqual(assembler.push(piece(false, 2, 0, 1, 2)), []);
});

test("a fragment that contradicts its frame ends the direct path", () => {
  const assembler = new FrameAssembler(() => undefined);
  assembler.push(piece(true, 1, 0, 2, 1));
  assert.equal(assembler.push(piece(true, 1, 1, 3, 1)), null);
  assert.equal(assembler.push(piece(false, 1, 1, 2, 1)), null);
});
