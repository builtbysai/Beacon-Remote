import assert from "node:assert/strict";
import test from "node:test";
import {
  openingDisplay,
  readViewPreferences,
  saveViewPreferences,
  startsWithAllDisplays,
  zoomStep,
} from "../src/view-preferences.js";

test("view choices are remembered per computer and anything else is ignored", () => {
  const store = new Map<string, string>();
  Object.assign(globalThis, {
    localStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, value),
    },
  });
  assert.deepEqual(readViewPreferences("a"), {});
  saveViewPreferences("a", { scale: "actual" });
  saveViewPreferences("a", { touch: "direct" });
  assert.deepEqual(readViewPreferences("a"), {
    scale: "actual",
    touch: "direct",
  });
  assert.deepEqual(readViewPreferences("b"), {});
  store.set(
    "beacon-remote:view:c",
    JSON.stringify({ scale: "huge", touch: "direct", grant: "x" }),
  );
  assert.deepEqual(readViewPreferences("c"), { touch: "direct" });
  saveViewPreferences("e", { scale: "200" });
  assert.deepEqual(readViewPreferences("e"), { scale: "200" });
  store.set("beacon-remote:view:d", "not json");
  assert.deepEqual(readViewPreferences("d"), {});
  assert.deepEqual(readViewPreferences(undefined), {});
});

test("pinch and Ctrl+wheel step through Fit, 100 %, 150 % and 200 % and stop at the ends", () => {
  assert.equal(zoomStep("fit", 1), "actual");
  assert.equal(zoomStep("actual", 1), "150");
  assert.equal(zoomStep("200", 1), "200");
  assert.equal(zoomStep("150", -1), "actual");
  assert.equal(zoomStep("fit", -1), "fit");
});

test("all displays open at once on a wide screen until something else is chosen", () => {
  const store = new Map<string, string>();
  let wide = true;
  Object.assign(globalThis, {
    localStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, value),
    },
    window: { matchMedia: () => ({ matches: wide }) },
  });
  try {
    assert.equal(startsWithAllDisplays("d"), true);
    wide = false;
    assert.equal(startsWithAllDisplays("d"), false);
    saveViewPreferences("d", { displays: "all" });
    assert.equal(startsWithAllDisplays("d"), true);
    wide = true;
    saveViewPreferences("d", { displays: "one" });
    assert.equal(startsWithAllDisplays("d"), false);

    const three = { count: 3, index: 0, all: false, canShowAll: true };
    assert.equal(openingDisplay("new", three), "all");
    assert.equal(openingDisplay("d", three), null);
    saveViewPreferences("d", { displays: "one", display: 2 });
    assert.equal(openingDisplay("d", three), 2);
    assert.equal(openingDisplay("d", { ...three, index: 2 }), null);
    // That display was unplugged since.
    assert.equal(openingDisplay("d", { ...three, count: 2 }), null);
    assert.equal(openingDisplay("d", { ...three, count: 1 }), null);
  } finally {
    delete (globalThis as { window?: unknown }).window;
  }
});
