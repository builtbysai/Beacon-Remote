import assert from "node:assert/strict";
import { test } from "node:test";
import {
  monitorLabel,
  nextDisplay,
  nextMonitor,
} from "../src/monitor-choice.js";

test("the monitor button goes through each monitor, then all at once, then back to the first", () => {
  const state = { count: 3, index: 0, all: false, canShowAll: true };
  assert.equal(nextMonitor(state), 1);
  assert.equal(nextMonitor({ ...state, index: 2 }), "all");
  assert.equal(nextMonitor({ ...state, index: 3, all: true }), 0);
  assert.equal(monitorLabel({ ...state, index: 1 }), "Monitor 2 of 3");
  assert.equal(
    monitorLabel({ ...state, index: 3, all: true }),
    "All 3 monitors",
  );
});

test("a computer that cannot show all monitors at once is never asked to", () => {
  const state = { count: 2, index: 1, all: false, canShowAll: false };
  assert.equal(nextMonitor(state), 0);
  // One monitor: nothing to combine.
  assert.equal(
    nextMonitor({ count: 1, index: 0, all: false, canShowAll: true }),
    0,
  );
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
