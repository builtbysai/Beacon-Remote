import assert from "node:assert/strict";
import { test } from "node:test";
import { size } from "../src/Health.js";

const GB = 1024 ** 3;
test("free space is never shown as more than there is", () => {
  assert.equal(size(2.79 * GB), "2.7 GB");
  assert.equal(size(13.9 * GB), "13 GB");
  assert.equal(size(0.04 * GB), "0 GB");
  assert.equal(size(999.9 * GB), "999 GB");
  assert.equal(size(1010 * GB), "1010 GB");
  assert.equal(size(1863 * GB), "1.8 TB");
});
