import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";

const site = "https://remote.example.test";
const source = await readFile(
  new URL("../public/sw.js", import.meta.url),
  "utf8",
);

/** The worker with an empty store and a network that can be switched off. */
function worker() {
  const kept = new Map<string, Response>();
  const at = (request: Request | string) =>
    new URL(typeof request === "string" ? request : request.url, site).pathname;
  const store = {
    match: async (request: Request | string) => kept.get(at(request))?.clone(),
    put: async (request: Request | string, response: Response) =>
      void kept.set(at(request), response),
    keys: async () => [...kept.keys()].map((path) => ({ url: site + path })),
    delete: async (request: Request) => kept.delete(at(request)),
  };
  const handlers = new Map<string, (event: unknown) => void>();
  const network = { up: true, page: "one" };
  runInNewContext(source, {
    self: {
      location: { origin: site },
      addEventListener: (name: string, handler: (event: unknown) => void) =>
        handlers.set(name, handler),
    },
    caches: { open: async () => store, match: store.match },
    fetch: async (request: Request | string) => {
      if (!network.up) throw new TypeError("offline");
      const html = (body: string) =>
        new Response(body, { headers: { "content-type": "text/html" } });
      const path = at(request);
      if (path === "/")
        return html(`<script src="/assets/${network.page}.js"></script>`);
      // The server answers with the page for a file that is gone.
      if (path === "/assets/gone.js") return html("the page");
      return new Response(path);
    },
    URL,
    Request,
    Response,
    setTimeout,
  });
  return {
    kept,
    network,
    /** The worker's answer, or undefined where it leaves the request alone. */
    async ask(path: string, mode = "cors", method = "GET") {
      let answer: Promise<Response> | undefined;
      const later: Promise<unknown>[] = [];
      handlers.get("fetch")!({
        request: { url: new URL(path, site).href, mode, method },
        respondWith: (value: Promise<Response>) => (answer = value),
        waitUntil: (value: Promise<unknown>) => later.push(value),
      });
      const response = await answer;
      await Promise.all(later);
      return response?.text();
    },
  };
}

test("leaves accounts, computers and downloads alone", async () => {
  const { ask, kept } = worker();
  assert.equal(await ask("/api/machines"), undefined);
  assert.equal(await ask("/api/google/start", "navigate"), undefined);
  assert.equal(await ask("/downloads/manifest.json"), undefined);
  assert.equal(await ask("/privacy", "navigate"), undefined);
  assert.equal(await ask("/assets/one.js", "cors", "POST"), undefined);
  assert.equal(
    await ask("https://elsewhere.example.test/assets/x.js"),
    undefined,
  );
  assert.equal(kept.size, 0);
});

test("starts without a network from the last page and its files", async () => {
  const { ask, network, kept } = worker();
  await ask("/", "navigate");
  network.up = false;
  assert.match((await ask("/", "navigate"))!, /one\.js/);
  assert.equal(await ask("/assets/one.js"), "/assets/one.js");
  network.up = true;
  network.page = "gone";
  // The new page is shown, but not kept: a file that it needs is missing.
  assert.match((await ask("/", "navigate"))!, /gone\.js/);
  assert.equal(kept.has("/assets/gone.js"), false);
  network.up = false;
  assert.match((await ask("/", "navigate"))!, /one\.js/);
});
