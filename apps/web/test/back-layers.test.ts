import assert from "node:assert/strict";
import test from "node:test";
import { addLayer, dropLayer, layerLeft, layerOf } from "../src/back-layers.js";

/** The browser's history for one page: pushState adds a step, back undoes one. */
function steps() {
  const stack: unknown[] = [null];
  let at = 0;
  return {
    get state() {
      return stack[at];
    },
    pushState(state: unknown) {
      stack.splice(at + 1);
      stack.push(state);
      at++;
    },
    back() {
      if (at > 0) at--;
    },
    get length() {
      return at + 1;
    },
  };
}

test("Back closes only the thing on top: a panel over the viewer, then the viewer", () => {
  const history = steps();
  const viewer = addLayer(history as unknown as History, "cover");
  const panel = addLayer(history as unknown as History, "cover");
  assert.deepEqual([viewer, panel], [1, 2]);
  history.back();
  // The panel's step went: it closes; the viewer under it stays.
  assert.equal(layerLeft(history as unknown as History, panel), true);
  assert.equal(layerLeft(history as unknown as History, viewer), false);
  history.back();
  assert.equal(layerLeft(history as unknown as History, viewer), true);
});

test("a window closed with its X takes its own step away, and only while it is on top", () => {
  const history = steps();
  const sheet = addLayer(history as unknown as History, "sheet");
  const dialog = addLayer(history as unknown as History, "dialog");
  dropLayer(history as unknown as History, dialog);
  assert.equal(layerOf(history.state), sheet);
  // Followed a link to another page meanwhile: that page's step stays.
  history.pushState(null);
  dropLayer(history as unknown as History, sheet);
  assert.equal(history.length, 3);
});

test("steps from anywhere else never count as a layer", () => {
  for (const state of [
    null,
    undefined,
    {},
    { layer: "2" },
    { layer: -1 },
    { layer: 1.5 },
    { cover: true },
  ])
    assert.equal(layerOf(state), 0);
});
