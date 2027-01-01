import assert from "node:assert/strict";
import test from "node:test";
import { pillStatus } from "../src/viewer-bars.js";

test("a minimized connection that has not shown its picture yet is connecting, not reconnecting", () => {
  assert.equal(pillStatus("connecting", false), "Connecting…");
  assert.equal(pillStatus("connecting", true), "Reconnecting…");
  assert.equal(pillStatus("viewing", true), "Connected");
  assert.equal(pillStatus("ended", false), "Disconnected");
});
