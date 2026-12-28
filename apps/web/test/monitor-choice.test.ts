import assert from "node:assert/strict";
import { test } from "node:test";
import { monitorLabel, nextDisplay } from "../src/monitor-choice.js";

test("the display button says what is shown", () => {
  const state = { count: 3, index: 1, all: false, canShowAll: true };
  assert.equal(monitorLabel(state), "Display 2");
  assert.equal(monitorLabel({ ...state, index: 3, all: true }), "All displays");
  assert.equal(monitorLabel({ ...state, count: 1, index: 0 }), "Display");
});

test("the display button goes from the main display to all, then to each other one", () => {
  const main = {
    id: "m",
    width: 1920,
    height: 1080,
    primary: true,
    x: 0,
    y: 0,
  };
  const side = { ...main, id: "s", primary: false, x: 1920 };
  assert.equal(nextDisplay([side, main], undefined), "all");
  assert.equal(nextDisplay([side, main], "all"), "s");
  assert.equal(nextDisplay([side, main], "s"), "m");
  // An older computer does not say where its displays are, so it is not asked for all.
  const older = [main, side].map((entry) => ({
    ...entry,
    x: undefined,
    y: undefined,
  }));
  assert.equal(nextDisplay(older, "m"), "s");
});
