import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MAX_HTML_BYTES,
  fittingHtml,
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
