import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MAX_HTML_BYTES,
  fittingHtml,
  mayReadUnasked,
  readLocalClipboard,
  writeLocalClipboard,
} from "../src/clipboard-formats.js";
import { ClipboardClient } from "../src/clipboard-client.js";

const blob = (text: string) => ({ text: async () => text });

test("formatted text goes with the text when it fits, and is left out when it does not", () => {
  assert.equal(fittingHtml("<b>x</b>"), "<b>x</b>");
  assert.equal(fittingHtml(""), undefined);
  assert.equal(fittingHtml("é".repeat(MAX_HTML_BYTES / 2 + 1)), undefined);
});

test("this device's clipboard is read with its HTML, or as plain text when only that is possible", async () => {
  const rich = {
    read: async () => [
      {
        types: ["text/plain", "text/html"],
        getType: async (type: string) =>
          blob(type === "text/html" ? "<i>hi</i>" : "hi"),
      },
    ],
    readText: async () => "unused",
  } as unknown as Clipboard;
  assert.deepEqual(await readLocalClipboard(rich), {
    text: "hi",
    html: "<i>hi</i>",
  });
  const plain = {
    read: async () => {
      throw new Error("not allowed");
    },
    readText: async () => "just text",
  } as unknown as Clipboard;
  assert.deepEqual(await readLocalClipboard(plain), { text: "just text" });
});

test("writing without formatting uses plain text", async () => {
  let written = "";
  const clipboard = {
    writeText: async (text: string) => {
      written = text;
    },
  } as unknown as Clipboard;
  await writeLocalClipboard({ text: "plain" }, clipboard);
  assert.equal(written, "plain");
});

test("the clipboard client sends and receives formatting beside the text", async () => {
  const sent: string[] = [];
  let pushed: unknown[] = [];
  const client = new ClipboardClient(
    { open: true, send: (text) => sent.push(text) },
    {
      mode: () => undefined,
      pushed: (...args) => {
        pushed = args;
      },
    },
  );
  const writing = client.write("hi", "<b>hi</b>");
  assert.deepEqual(JSON.parse(sent[0] ?? "null"), {
    op: "write",
    text: "hi",
    html: "<b>hi</b>",
  });
  client.receive(JSON.stringify({ type: "written", chars: 2 }));
  await writing;
  const reading = client.read();
  client.receive(
    JSON.stringify({
      type: "clipboard",
      text: "there",
      truncated: false,
      html: "<i>there</i>",
    }),
  );
  assert.deepEqual(await reading, {
    text: "there",
    truncated: false,
    html: "<i>there</i>",
  });
  client.receive(
    JSON.stringify({
      type: "clipboard",
      text: "auto",
      truncated: false,
      html: "<u>auto</u>",
      auto: true,
    }),
  );
  assert.deepEqual(pushed, ["auto", false, "<u>auto</u>"]);
});

test("images move only when both sides said so, in pieces, with one answer", async () => {
  const sent: Record<string, unknown>[] = [];
  let pushedImage: Blob | null = null;
  const client = new ClipboardClient(
    { open: true, send: (text) => sent.push(JSON.parse(text)) },
    {
      mode: () => undefined,
      pushed: () => undefined,
      pushedImage: (png) => {
        pushedImage = png;
      },
    },
  );
  client.hello();
  assert.deepEqual(sent[0], { op: "hello", images: true });
  assert.equal(client.images, false, "until the computer says it takes images");
  client.receive(
    JSON.stringify({
      type: "mode",
      mode: "button",
      approved: true,
      images: true,
    }),
  );
  assert.equal(client.images, true);
  // A 100 KB image goes in three pieces; the computer answers once.
  const png = new Blob([new Uint8Array(100_000).fill(7)], {
    type: "image/png",
  });
  const writing = client.writeImage(png);
  await new Promise((resolve) => setTimeout(resolve, 0));
  const pieces = sent.slice(1);
  assert.equal(pieces.length, 3);
  assert.deepEqual(
    pieces.map((piece) => [piece.op, piece.more]),
    [
      ["write-image", true],
      ["image-part", true],
      ["image-part", false],
    ],
  );
  assert.equal(pieces[0]?.size, 100_000);
  client.receive(JSON.stringify({ type: "written-image", bytes: 100_000 }));
  await writing;
  // A read answered with an image: announced, then its pieces.
  const reading = client.read();
  const bytes = Buffer.from([1, 2, 3, 4, 5]).toString("base64");
  client.receive(
    JSON.stringify({
      type: "clipboard",
      text: "",
      truncated: false,
      image: { mime: "image/png", size: 5 },
    }),
  );
  client.receive(
    JSON.stringify({ type: "image-part", data: bytes.slice(0, 4), more: true }),
  );
  client.receive(
    JSON.stringify({ type: "image-part", data: bytes.slice(4), more: false }),
  );
  const result = await reading;
  assert.ok(result.image);
  assert.deepEqual(
    [...new Uint8Array(await result.image.arrayBuffer())],
    [1, 2, 3, 4, 5],
  );
  // A pushed image goes to the page.
  client.receive(
    JSON.stringify({
      type: "clipboard",
      text: "",
      truncated: false,
      auto: true,
      image: { mime: "image/png", size: 5 },
    }),
  );
  client.receive(
    JSON.stringify({ type: "image-part", data: bytes, more: false }),
  );
  assert.ok(pushedImage);
});

test("a page without an image handler does not ask for images", () => {
  const sent: string[] = [];
  const client = new ClipboardClient(
    { open: true, send: (text) => sent.push(text) },
    { mode: () => undefined, pushed: () => undefined },
  );
  client.hello();
  assert.deepEqual(JSON.parse(sent[0] ?? "null"), { op: "hello" });
});

test("files just sent go on the computer's clipboard only when it says it can", async () => {
  const sent: Record<string, unknown>[] = [];
  const client = new ClipboardClient(
    { open: true, send: (text) => sent.push(JSON.parse(text)) },
    { mode: () => undefined, pushed: () => undefined },
  );
  await assert.rejects(
    client.writeFiles(2),
    "not before the computer offers it",
  );
  client.receive(
    JSON.stringify({ type: "mode", mode: "auto", approved: true, files: true }),
  );
  assert.equal(client.files, true);
  const writing = client.writeFiles(2);
  assert.deepEqual(sent.at(-1), { op: "write-files", count: 2 });
  client.receive(JSON.stringify({ type: "written-files", count: 2 }));
  await writing;
});

test("the clipboard is read by itself only after the browser allowed it", async () => {
  const answer = (state: string) =>
    ({ query: async () => ({ state }) }) as unknown as Permissions;
  assert.equal(await mayReadUnasked(answer("granted")), true);
  assert.equal(await mayReadUnasked(answer("prompt")), false);
  assert.equal(await mayReadUnasked(answer("denied")), false);
  const cannotSay = {
    query: async () => {
      throw new TypeError("unknown permission");
    },
  } as unknown as Permissions;
  assert.equal(await mayReadUnasked(cannotSay), false);
});
