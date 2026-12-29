import assert from "node:assert/strict";
import test from "node:test";
import { chooseLessData, limitedLine, usesLessData } from "../src/less-data.js";

test("less data by itself on a limited line, and a choice counts for that kind of line", () => {
  const store = new Map<string, string>();
  Object.assign(globalThis, {
    localStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, value),
    },
  });
  const line = (say: object) => Object.assign(new EventTarget(), say);
  assert.equal(limitedLine(line({ type: "cellular" })), true);
  assert.equal(limitedLine(line({ type: "wifi", saveData: true })), true);
  assert.equal(limitedLine(line({ type: "wifi", saveData: false })), false);
  assert.equal(limitedLine(undefined), false);

  assert.equal(usesLessData(false), false);
  assert.equal(usesLessData(true), true);
  // Full quality chosen on mobile data: Wi-Fi is not affected by it, and the choice is still there afterwards.
  chooseLessData(false, true);
  assert.equal(usesLessData(true), false);
  assert.equal(usesLessData(false), false);
  // Less data chosen on Wi-Fi: mobile data has it anyway.
  chooseLessData(true, false);
  assert.equal(usesLessData(false), true);
  assert.equal(usesLessData(true), true);
  store.set("beacon-remote:less-data", "not json");
  assert.equal(usesLessData(true), true);
});
