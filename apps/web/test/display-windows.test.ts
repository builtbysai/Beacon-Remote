import assert from "node:assert/strict";
import { test } from "node:test";
import { partOf } from "../src/display-windows.js";
import { physicalPoint } from "../src/remote-input.js";

// The main display, a larger one left of and above it, and a small upright one to the right.
const screens = [
  { x: 0, y: 0, width: 1920, height: 1080 },
  { x: -2560, y: -360, width: 2560, height: 1440 },
  { x: 1920, y: 0, width: 900, height: 1600 },
];
const all = { x: -2560, y: -360, width: 5380, height: 1960 };

test("a display fills its window, and a point in it is that point on the computer", () => {
  // The picture is smaller than the desktop: all displays are drawn at one scale.
  const picture = { width: 3840, height: 1398 };
  for (const [index, screen] of screens.entries()) {
    const at = partOf(screens, [index], 1000, 700);
    const seen = {
      left: at.left + at.cut.left,
      top: at.top + at.cut.top,
      width: at.width - at.cut.left - at.cut.right,
      height: at.height - at.cut.top - at.cut.bottom,
    };
    // As large as the window allows, in the middle, its shape kept.
    assert.ok(seen.width <= 1000.01 && seen.height <= 700.01);
    assert.ok(seen.width > 999.9 || seen.height > 699.9);
    assert.ok(Math.abs(seen.left - (1000 - seen.width) / 2) < 0.01);
    assert.ok(
      Math.abs(seen.width / seen.height - screen.width / screen.height) < 0.001,
    );
    for (const [across, down] of [
      [0.02, 0.02],
      [0.5, 0.5],
      [0.98, 0.98],
    ] as const) {
      const point = physicalPoint(
        seen.left + seen.width * across,
        seen.top + seen.height * down,
        at as unknown as DOMRect,
        picture.width,
        picture.height,
        all.width,
        all.height,
      )!;
      assert.ok(
        Math.abs(point.x + all.x - (screen.x + screen.width * across)) < 4,
      );
      assert.ok(
        Math.abs(point.y + all.y - (screen.y + screen.height * down)) < 4,
      );
    }
  }
});

test("the viewer keeps the displays that have no window", () => {
  const at = partOf(screens, [0, 2], 1410, 800);
  assert.equal(Math.round(at.cut.left), 1280);
  assert.equal(Math.round(at.cut.right), 0);
});
