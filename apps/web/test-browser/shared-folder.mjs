// The shared folder's own questions in a real browser: nothing changes without the person's answer in the page, and no
// browser pop-up opens. The component is mounted alone, with synthetic entries.
import assert from "node:assert/strict";
import { join, resolve } from "node:path";
import { createServer } from "vite";
import { openViewer } from "../../../scripts/acceptance/viewer.mjs";

const root = resolve(import.meta.dirname, "../../..");
const server = await createServer({
  configFile: false,
  root: join(root, "apps/web"),
  server: { host: "127.0.0.1", port: 0, strictPort: true },
  plugins: [
    {
      name: "blank-page",
      configureServer(vite) {
        vite.middlewares.use((request, response, next) => {
          if (request.url !== "/blank") return next();
          response.setHeader("Content-Type", "text/html");
          response.end("<!doctype html><div id=root></div>");
        });
      },
    },
  ],
});
await server.listen();
let browser;
try {
  const origin = `http://127.0.0.1:${server.httpServer.address().port}`;
  browser = await openViewer({ origin, cookie: "synthetic-fixture-only" });
  const mount = `(async () => {
    window.done = []; window.popups = 0;
    window.confirm = window.prompt = window.alert = () => { window.popups++; return null; };
    const pick = (module) => module.default ?? module;
    const React = pick(await import("/@id/react"));
    const { createRoot } = pick(await import("/@id/react-dom/client"));
    const { SharedFolder } = await import("/src/SharedFolder.tsx");
    const note = (what) => (...given) => window.done.push([what, ...given]);
    createRoot(document.getElementById("root")).render(
      React.createElement(SharedFolder, {
        entries: [{ name: "notes.txt", isDir: false, size: 5 }, { name: "photos", isDir: true, size: 0 }],
        onDownload: (entry) => window.done.push(["download", entry.name]),
        onDelete: note("delete"), onRename: note("rename"), onNewFolder: note("new"),
      }));
    return true;
  })()`;
  // Vite may reload once while it prepares React for the first visit.
  for (let attempt = 0; ; attempt++) {
    await browser.goto(`${origin}/blank`);
    try {
      await browser.evaluate(mount);
      await new Promise((done) => setTimeout(done, 300));
      if (await browser.evaluate("!!document.querySelector('ul')")) break;
    } catch (error) {
      if (attempt === 4) throw error;
    }
    assert.ok(attempt < 4, "The shared folder did not appear");
  }
  const settle = () => new Promise((done) => setTimeout(done, 100));
  const click = async (text) => {
    assert.ok(await browser.clickText(text), `No button "${text}"`);
    await settle();
  };
  const focused = () =>
    browser.evaluate(
      "document.activeElement.getAttribute('aria-label') ?? document.activeElement.textContent",
    );
  const type = async (text) => {
    await browser.evaluate("document.activeElement.select()");
    await browser.command("Input.insertText", { text });
    await settle();
  };
  const press = async (key, code, text) => {
    for (const kind of ["keyDown", "keyUp"])
      await browser.command("Input.dispatchKeyEvent", {
        type: kind,
        key,
        code: key,
        windowsVirtualKeyCode: code,
        ...(kind === "keyDown" && text ? { text } : {}),
      });
    await settle();
  };
  const done = () => browser.evaluate("window.done");

  await click("Delete notes.txt");
  assert.equal(await focused(), "Keep", "the careful answer has the keyboard");
  await click("Keep");
  assert.deepEqual(await done(), []);
  await click("Delete notes.txt");
  await click("Delete");
  assert.deepEqual(await done(), [["delete", "notes.txt"]]);

  await click("Rename photos");
  assert.equal(await focused(), "New name for photos");
  await type("holiday");
  await press("Escape", 27);
  assert.equal((await done()).length, 1, "Escape renames nothing");
  await click("Rename photos");
  await click("Rename");
  assert.equal((await done()).length, 1, "the same name changes nothing");
  await click("Rename photos");
  await type(" holiday ");
  await press("Enter", 13, "\r");
  assert.deepEqual((await done()).at(-1), ["rename", "photos", "holiday"]);

  await click("New folder");
  assert.equal(await focused(), "New folder name");
  assert.equal(await browser.clickText("Create folder"), false, "needs a name");
  await type("work");
  await click("Create folder");
  assert.deepEqual((await done()).at(-1), ["new", "work"]);
  assert.equal(await browser.evaluate("window.popups"), 0);
  console.log("PASS shared folder questions stay in the page");
} finally {
  await browser?.close();
  await server.close();
}
