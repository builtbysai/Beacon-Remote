import assert from "node:assert/strict";
import test from "node:test";
import { keep, keptFolder, readChoice, readText } from "../src/tab-memory.js";

function storage() {
  const items = new Map<string, string>();
  return {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => void items.set(key, value),
    removeItem: (key: string) => void items.delete(key),
    items,
  };
}

test("a page opens where it was left in this tab, and only at a place that still exists", () => {
  const store = storage();
  assert.equal(
    readChoice(
      "settings-section",
      ["account", "security", "team"],
      "account",
      store,
    ),
    "account",
  );
  keep("settings-section", "security", store);
  assert.equal(
    readChoice(
      "settings-section",
      ["account", "security", "team"],
      "account",
      store,
    ),
    "security",
  );
  keep("settings-section", "billing", store);
  assert.equal(
    readChoice(
      "settings-section",
      ["account", "security", "team"],
      "account",
      store,
    ),
    "account",
  );
});

test("an emptied search is forgotten, and a long one is cut", () => {
  const store = storage();
  keep("device-search", "studio", store);
  assert.equal(readText("device-search", 100, store), "studio");
  keep("device-search", "", store);
  assert.equal(store.items.size, 0);
  keep("device-search", "x".repeat(500), store);
  assert.equal(readText("device-search", 100, store).length, 100);
});

test("blocked storage never breaks the page", () => {
  const blocked = {
    getItem: () => {
      throw new Error("blocked");
    },
    setItem: () => {
      throw new Error("blocked");
    },
    removeItem: () => {
      throw new Error("blocked");
    },
  };
  assert.equal(
    readChoice("activity-filter", ["all", "warnings"], "all", blocked),
    "all",
  );
  assert.equal(readText("device-search", 100, blocked), "");
  assert.doesNotThrow(() => keep("device-search", "a", blocked));
  assert.doesNotThrow(() => keep("x", "a", null));
});

test("the shared folder opens at the folder left open, never at a made-up path", () => {
  const store = storage();
  keep("files:pc-1", JSON.stringify(["Projects", "2026"]), store);
  assert.deepEqual(keptFolder("pc-1", store), ["Projects", "2026"]);
  assert.deepEqual(keptFolder("pc-2", store), []);
  assert.deepEqual(keptFolder(undefined, store), []);
  for (const bad of [
    '["..", "Windows"]',
    '["a/b"]',
    '["a\\\\b"]',
    '[""]',
    "[1]",
    '{"a":1}',
    "not json",
  ]) {
    keep("files:pc-1", bad, store);
    assert.deepEqual(keptFolder("pc-1", store), [], bad);
  }
});
