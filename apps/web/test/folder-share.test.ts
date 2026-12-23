import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FolderShare,
  MAX_READ,
  parseRequest,
  validName,
} from "../src/folder-share.js";

test("names and requests follow the same rules as the computer", () => {
  for (const good of ["report.docx", "My Photos", "été"])
    assert.ok(validName(good));
  for (const bad of ["", ".", "..", "a/b", "c:", "trail.", "CON", "nul.txt"])
    assert.ok(!validName(bad), bad);
  assert.deepEqual(parseRequest('{"op":"list","id":1,"path":["a"]}'), {
    op: "list",
    id: 1,
    path: ["a"],
  });
  assert.equal(parseRequest('{"op":"list","id":1,"path":[".."]}'), null);
  assert.equal(
    parseRequest(
      JSON.stringify({
        op: "read",
        id: 1,
        path: ["a"],
        offset: 0,
        length: MAX_READ + 1,
      }),
    ),
    null,
  );
  assert.equal(parseRequest('{"op":"write","id":1,"path":["a"]}'), null);
  assert.equal(parseRequest('{"op":"list","id":1,"path":["a"],"x":1}'), null);
});

// A tiny in-memory folder with the browser's handle shape.
const file = (name: string, text: string) => ({
  kind: "file" as const,
  name,
  getFile: async () => new File([text], name, { lastModified: 5 }),
});
const folder = (name: string, children: unknown[]): unknown => ({
  kind: "directory" as const,
  name,
  async *values() {
    yield* children;
  },
  async getDirectoryHandle(child: string) {
    const found = children.find(
      (c) =>
        (c as { name: string; kind: string }).name === child &&
        (c as { kind: string }).kind === "directory",
    );
    if (!found) throw new DOMException("", "NotFoundError");
    return found;
  },
  async getFileHandle(child: string) {
    const found = children.find(
      (c) =>
        (c as { name: string; kind: string }).name === child &&
        (c as { kind: string }).kind === "file",
    );
    if (!found) throw new DOMException("", "NotFoundError");
    return found;
  },
});

test("the shared folder answers lists and ranged reads, and says when something is missing", async () => {
  const root = folder("root", [
    file("a.txt", "hello world"),
    folder("sub", []),
  ]);
  const texts: string[] = [];
  const pieces: ArrayBuffer[] = [];
  const share = new FolderShare(root as FileSystemDirectoryHandle, {
    sendText: (text) => texts.push(text),
    sendBinary: (data) => pieces.push(data),
  });
  share.receive('{"op":"list","id":1,"path":[]}');
  share.receive('{"op":"read","id":2,"path":["a.txt"],"offset":6,"length":5}');
  share.receive('{"op":"list","id":3,"path":["nope"]}');
  await new Promise((resolve) => setTimeout(resolve, 20));
  const list = JSON.parse(texts.find((t) => t.includes('"id":1')) ?? "{}");
  assert.deepEqual(
    list.entries.map((e: { name: string; dir: boolean }) => [e.name, e.dir]),
    [
      ["a.txt", false],
      ["sub", true],
    ],
  );
  assert.equal(pieces.length, 1);
  const view = new DataView(pieces[0]!);
  assert.equal(view.getUint32(0), 2);
  assert.equal(Number(view.getBigUint64(4)), 6);
  assert.equal(new TextDecoder().decode(pieces[0]!.slice(12)), "world");
  assert.ok(
    texts.some((t) => t === JSON.stringify({ id: 3, error: "missing" })),
  );
});
