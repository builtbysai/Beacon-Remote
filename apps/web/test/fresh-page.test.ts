import assert from "node:assert/strict";
import test from "node:test";
import { pageFiles, refreshPage } from "../src/fresh-page.js";

const html = (name: string) =>
  `<link href="/assets/${name}.css"><script src="/assets/${name}.js"></script>`;
const page = (over: object = {}) => {
  const loaded: string[] = [];
  return {
    loaded,
    running: pageFiles(html("old")),
    ask: async (): Promise<string | null> => html("new"),
    idle: () => true,
    tried: (): string | null => loaded.at(-1) ?? null,
    reload: (files: string) => void loaded.push(files),
    ...over,
  };
};

test("a newer page is loaded once", async () => {
  const one = page();
  assert.equal(await refreshPage(one), true);
  // The same old page again (kept by the browser): not in circles.
  assert.equal(await refreshPage(one), false);
  assert.equal(one.loaded.length, 1);
});

test("the same page, no answer or an answer that is not the site change nothing", async () => {
  for (const ask of [
    async () => html("old"),
    async () => null,
    async () => "Sign in to this Wi-Fi",
    async () => Promise.reject(new Error("offline")),
  ])
    assert.equal(await refreshPage(page({ ask })), false);
});

test("nobody loses a connection or something half written", async () => {
  assert.equal(await refreshPage(page({ idle: () => false })), false);
  let asked = false;
  const started = page({
    idle: () => !asked,
    ask: async () => {
      asked = true;
      return html("new");
    },
  });
  assert.equal(await refreshPage(started), false);
  assert.equal(started.loaded.length, 0);
});
