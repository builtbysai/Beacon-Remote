import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FolderShare,
  MAX_READ,
  MAX_WRITE,
  parsePiece,
  parseRequest,
  piece,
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

// A writable in-memory folder with the browser's handle shape: writes go to a copy swapped in on close, removing a
// folder that still has entries fails, and handles can be renamed with move().
type Node = { kind: "file"; name: string; text: string } | MemoryFolder;
type MemoryFolder = { kind: "directory"; name: string; children: Node[] };
const memoryFile = (name: string, text: string): Node => ({
  kind: "file",
  name,
  text,
});
const memoryFolder = (name: string, children: Node[]): MemoryFolder => ({
  kind: "directory",
  name,
  children,
});
function handle(node: Node, parent: MemoryFolder | null): unknown {
  const move = async (to: string) => {
    if (!parent) throw new DOMException("", "InvalidModificationError");
    node.name = to;
  };
  if (node.kind === "file")
    return {
      kind: "file",
      name: node.name,
      move,
      getFile: async () => new File([node.text], node.name),
      createWritable: async () => {
        let copy = new Uint8Array(0);
        return {
          write: async (chunk: { position: number; data: Uint8Array }) => {
            const end = chunk.position + chunk.data.length;
            if (end > copy.length) {
              const grown = new Uint8Array(end);
              grown.set(copy);
              copy = grown;
            }
            copy.set(chunk.data, chunk.position);
          },
          close: async () => {
            node.text = new TextDecoder().decode(copy);
          },
          abort: async () => undefined,
        };
      },
    };
  const find = (name: string, kind: Node["kind"]) =>
    node.children.find((c) => c.name === name && c.kind === kind);
  return {
    kind: "directory",
    name: node.name,
    move,
    async *values() {
      for (const child of node.children) yield handle(child, node);
    },
    async getDirectoryHandle(name: string, options?: { create?: boolean }) {
      let found = find(name, "directory");
      if (!found && options?.create) {
        found = memoryFolder(name, []);
        node.children.push(found);
      }
      if (!found) throw new DOMException("", "NotFoundError");
      return handle(found, node);
    },
    async getFileHandle(name: string, options?: { create?: boolean }) {
      let found = find(name, "file");
      if (!found && options?.create) {
        found = memoryFile(name, "");
        node.children.push(found);
      }
      if (!found) throw new DOMException("", "NotFoundError");
      return handle(found, node);
    },
    async removeEntry(name: string) {
      const found = node.children.find((c) => c.name === name);
      if (!found) throw new DOMException("", "NotFoundError");
      if (found.kind === "directory" && found.children.length)
        throw new DOMException("", "InvalidModificationError");
      node.children = node.children.filter((c) => c !== found);
    },
  };
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
const answers = (texts: string[]) =>
  Object.fromEntries(
    texts
      .map((t) => JSON.parse(t))
      .filter((a) => "id" in a)
      .map((a) => [a.id, a.done ? "done" : a.error]),
  );
function share(root: MemoryFolder, write: boolean) {
  const texts: string[] = [];
  const folderShare = new FolderShare(
    handle(root, null) as FileSystemDirectoryHandle,
    { sendText: (text) => texts.push(text), sendBinary: () => undefined },
    write,
  );
  return { folderShare, texts };
}
const text = (s: string) => new TextEncoder().encode(s);

test("a read-only share says so first and refuses every change", async () => {
  const root = memoryFolder("root", [
    memoryFile("a.txt", "keep"),
    memoryFolder("sub", []),
  ]);
  const { folderShare, texts } = share(root, false);
  folderShare.start();
  assert.deepEqual(JSON.parse(texts[0]!), { op: "share", write: false });
  folderShare.receive('{"op":"write","id":1,"path":["a.txt"],"size":2}');
  folderShare.receiveBinary(piece(1, 0, text("no")));
  folderShare.receive('{"op":"commit","id":1}');
  folderShare.receive('{"op":"delete","id":2,"path":["a.txt"]}');
  folderShare.receive('{"op":"rename","id":3,"path":["a.txt"],"to":"b.txt"}');
  folderShare.receive('{"op":"mkdir","id":4,"path":["new"]}');
  await settle();
  assert.deepEqual(answers(texts), {
    1: "invalid",
    2: "denied",
    3: "denied",
    4: "denied",
  });
  assert.deepEqual(
    root.children.map((c) => c.name),
    ["a.txt", "sub"],
  );
  assert.equal((root.children[0] as { text: string }).text, "keep");
});

test("a read-write share saves files the computer sends, and deletes, renames and makes folders", async () => {
  const root = memoryFolder("root", [
    memoryFile("a.txt", "old"),
    memoryFolder("full", [memoryFile("x", "")]),
  ]);
  const { folderShare, texts } = share(root, true);
  folderShare.start();
  assert.deepEqual(JSON.parse(texts[0]!), { op: "share", write: true });
  // A changed file in two pieces, and a new file in a new folder.
  folderShare.receive('{"op":"write","id":1,"path":["a.txt"],"size":11}');
  folderShare.receiveBinary(piece(1, 0, text("hello ")));
  folderShare.receiveBinary(piece(1, 6, text("there")));
  folderShare.receive('{"op":"commit","id":1}');
  folderShare.receive('{"op":"mkdir","id":2,"path":["made"]}');
  await settle();
  folderShare.receive('{"op":"write","id":3,"path":["made","n.txt"],"size":0}');
  folderShare.receive('{"op":"commit","id":3}');
  folderShare.receive('{"op":"rename","id":4,"path":["a.txt"],"to":"b.txt"}');
  folderShare.receive('{"op":"delete","id":5,"path":["full"]}');
  await settle();
  assert.deepEqual(answers(texts), {
    1: "done",
    2: "done",
    3: "done",
    4: "done",
    5: "denied",
  });
  const b = root.children.find((c) => c.name === "b.txt") as { text: string };
  assert.equal(b.text, "hello there");
  const made = root.children.find((c) => c.name === "made") as MemoryFolder;
  assert.deepEqual(
    made.children.map((c) => c.name),
    ["n.txt"],
  );
  assert.ok(
    root.children.some((c) => c.name === "full"),
    "a folder that is not empty here stays",
  );
  folderShare.receive('{"op":"delete","id":6,"path":["b.txt"]}');
  await settle();
  assert.equal(answers(texts)[6], "done");
  assert.ok(!root.children.some((c) => c.name === "b.txt"));
});

test("a file that arrives out of order, short, or when sharing ends never replaces the one here", async () => {
  const root = memoryFolder("root", [memoryFile("a.txt", "keep")]);
  const { folderShare, texts } = share(root, true);
  folderShare.receive('{"op":"write","id":1,"path":["a.txt"],"size":4}');
  folderShare.receiveBinary(piece(1, 2, text("zz")));
  folderShare.receive('{"op":"commit","id":1}');
  folderShare.receive('{"op":"write","id":2,"path":["a.txt"],"size":4}');
  folderShare.receiveBinary(piece(2, 0, text("zz")));
  folderShare.receive('{"op":"commit","id":2}');
  folderShare.receive('{"op":"write","id":3,"path":["a.txt"],"size":2}');
  folderShare.receiveBinary(piece(3, 0, text("zzz")));
  folderShare.receive('{"op":"commit","id":3}');
  await settle();
  assert.deepEqual(answers(texts), {
    1: "invalid",
    2: "invalid",
    3: "invalid",
  });
  folderShare.receive('{"op":"write","id":4,"path":["a.txt"],"size":2}');
  folderShare.receiveBinary(piece(4, 0, text("zz")));
  folderShare.close();
  folderShare.receive('{"op":"commit","id":4}');
  await settle();
  assert.equal((root.children[0] as { text: string }).text, "keep");
});

test("change requests are checked like the computer checks them", () => {
  assert.deepEqual(
    parseRequest('{"op":"write","id":1,"path":["a"],"size":3}'),
    { op: "write", id: 1, path: ["a"], size: 3 },
  );
  assert.equal(
    parseRequest(
      JSON.stringify({ op: "write", id: 1, path: ["a"], size: MAX_WRITE + 1 }),
    ),
    null,
  );
  assert.equal(parseRequest('{"op":"write","id":1,"path":[],"size":3}'), null);
  assert.equal(parseRequest('{"op":"delete","id":1,"path":[]}'), null);
  assert.equal(
    parseRequest('{"op":"rename","id":1,"path":["a"],"to":"b/c"}'),
    null,
  );
  assert.equal(
    parseRequest('{"op":"rename","id":1,"path":["a"],"to":".."}'),
    null,
  );
  assert.deepEqual(parseRequest('{"op":"commit","id":7}'), {
    op: "commit",
    id: 7,
  });
  assert.equal(parsePiece(new ArrayBuffer(4)), null);
  assert.deepEqual(parsePiece(piece(9, 3, text("ab")))?.offset, 3);
});

test("a locked computer is told apart from a drive that ended, and its letter follows at the unlock", () => {
  const share = new FolderShare(
    folder("root", []) as FileSystemDirectoryHandle,
    { sendText: () => undefined, sendBinary: () => undefined },
  );
  const said: unknown[] = [];
  share.onStatus = (status) => said.push(status);
  share.receive('{"op":"ready","letter":"Z:"}');
  share.receive('{"op":"paused"}');
  share.receive('{"op":"ready","letter":"Y:"}');
  share.close();
  share.receive('{"op":"paused"}');
  assert.deepEqual(said, [{ letter: "Z:" }, "paused", { letter: "Y:" }]);
});
