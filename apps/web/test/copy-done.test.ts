import assert from "node:assert/strict";
import { test } from "node:test";
import { copyDone } from "../src/copy-done.js";
import type { Job } from "../src/file-queue.js";

const list = (...states: Job["status"][]): Job[] =>
  states.map((status, id) => ({
    id,
    status,
    direction: "up",
    name: `secret-${id}.txt`,
    folder: [],
    size: 1,
    done: 0,
  }));

test("a finished list is told once, with what became of it and no names", () => {
  assert.equal(copyDone(list("active"), list("done")), "1 file copied");
  assert.equal(
    copyDone(list("done", "active", "waiting"), list("done", "done", "failed")),
    "1 file copied, 1 failed",
  );
  assert.equal(
    copyDone(list("active", "waiting"), list("failed", "failed")),
    "2 files could not be copied",
  );
});
test("nothing is told while files are on their way, after a cancel, or twice", () => {
  assert.equal(
    copyDone(list("active", "waiting"), list("done", "active")),
    null,
  );
  assert.equal(copyDone(list("active"), list("cancelled")), null);
  assert.equal(copyDone(list("done"), list("done")), null);
  assert.equal(copyDone([], []), null);
});
