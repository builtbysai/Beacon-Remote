import assert from "node:assert/strict";
import { test } from "node:test";
import { DRIVE_CHUNK, DriveClient } from "../src/drive-client.js";
import {
  chosenFiles,
  filesIn,
  type LocalFolder,
  saveCopies,
  sendCopies,
  sharedFilesIn,
} from "../src/file-copy.js";
import {
  type Copy,
  FileQueue,
  type Job,
  type Outcome,
  queueSummary,
} from "../src/file-queue.js";
import type { FileSender } from "../src/file-transfer.js";

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
const states = (jobs: Job[]) => jobs.map((job) => job.status);

function copy(name: string, run: Copy["run"]): Copy {
  return { direction: "up", name, folder: [], size: 10, run };
}

/** Waits for what should happen rather than for a time a busy computer can miss. */
const until = async (met: () => boolean) => {
  for (let i = 0; i < 400 && !met(); i++)
    await new Promise((resolve) => setTimeout(resolve, 5));
};

test("one file at a time; a failure does not stop the rest and can be tried again", async () => {
  let jobs: Job[] = [];
  const queue = new FileQueue((next) => (jobs = next));
  let running = 0;
  let broken = true;
  const run = (outcome: () => Outcome) => async () => {
    assert.equal(++running, 1);
    await settle();
    running--;
    return outcome();
  };
  queue.add([
    copy(
      "a",
      run(() => ({ status: "done" })),
    ),
    copy(
      "b",
      run(() =>
        broken ? { status: "failed", note: "Disk full." } : { status: "done" },
      ),
    ),
    copy(
      "c",
      run(() => ({ status: "done" })),
    ),
  ]);
  await until(() => states(jobs).join() === "done,failed,done");
  assert.deepEqual(states(jobs), ["done", "failed", "done"]);
  assert.equal(jobs[1]!.note, "Disk full.");
  assert.equal(queueSummary(jobs), "2 copied · 1 failed");
  broken = false;
  queue.retry();
  await until(() => states(jobs).join() === "done,done,done");
  assert.deepEqual(states(jobs), ["done", "done", "done"]);
  queue.clearFinished();
  assert.equal(queueSummary(jobs), "");
});

test("a lost connection holds the list and it carries on once the connection is back", async () => {
  let jobs: Job[] = [];
  const queue = new FileQueue((next) => (jobs = next));
  let connected = false;
  const run = async (): Promise<Outcome> => ({
    status: connected ? "done" : "interrupted",
  });
  queue.add([copy("a", run), copy("b", run)]);
  await settle();
  assert.deepEqual(states(jobs), ["waiting", "waiting"]);
  connected = true;
  queue.resume();
  await settle();
  assert.deepEqual(states(jobs), ["done", "done"]);
});

test("a file that loses the connection every time is given up, and the next one goes", async () => {
  let jobs: Job[] = [];
  const queue = new FileQueue((next) => (jobs = next));
  queue.add([
    copy("a", async (_, progress) => {
      progress(5);
      return { status: "interrupted" };
    }),
    copy("b", async () => ({ status: "done" })),
  ]);
  for (let n = 0; n < 4; n++) {
    await settle();
    assert.deepEqual(states(jobs), ["waiting", "waiting"]);
    queue.resume();
  }
  await settle();
  assert.deepEqual(states(jobs), ["failed", "done"]);
});

test("cancelling one file leaves the others; closing stops everything", async () => {
  let jobs: Job[] = [];
  const queue = new FileQueue((next) => (jobs = next));
  const hang: Copy["run"] = (signal) =>
    new Promise((resolve) =>
      signal.addEventListener("abort", () => resolve({ status: "failed" })),
    );
  queue.add([copy("a", hang), copy("b", hang), copy("c", hang)]);
  queue.cancel(jobs[0]!.id);
  await settle();
  assert.deepEqual(states(jobs), ["cancelled", "active", "waiting"]);
  queue.close();
  await settle();
  assert.deepEqual(states(jobs), ["cancelled", "cancelled", "cancelled"]);
});

/** A folder of this device, as the browser's picker gives it. */
class Folder {
  readonly kind = "directory";
  entries = new Map<string, Folder | Uint8Array>();
  constructor(readonly name: string) {}
  async *values() {
    for (const [name, entry] of this.entries)
      yield entry instanceof Folder ? entry : this.handle(name);
  }
  private handle(name: string) {
    return {
      kind: "file",
      name,
      getFile: async () =>
        new File([this.entries.get(name) as Uint8Array<ArrayBuffer>], name),
      createWritable: async () => {
        const parts: Uint8Array[] = [];
        return {
          write: async (bytes: Uint8Array) => void parts.push(bytes),
          close: async () =>
            void this.entries.set(name, new Uint8Array(Buffer.concat(parts))),
          abort: async () => undefined,
        };
      },
    };
  }
  async getFileHandle(name: string, options?: { create?: boolean }) {
    const entry = this.entries.get(name);
    if (entry instanceof Folder)
      throw new DOMException("", "TypeMismatchError");
    if (!entry) {
      if (!options?.create) throw new DOMException("", "NotFoundError");
      this.entries.set(name, new Uint8Array());
    }
    return this.handle(name);
  }
  async getDirectoryHandle(name: string, options?: { create?: boolean }) {
    let entry = this.entries.get(name);
    if (!entry && options?.create) {
      entry = new Folder(name);
      this.entries.set(name, entry);
    }
    if (!(entry instanceof Folder)) throw new DOMException("", "NotFoundError");
    return entry;
  }
  async removeEntry(name: string) {
    this.entries.delete(name);
  }
}
const asLocal = (folder: Folder) => folder as unknown as LocalFolder;

/** The computer's shared folder: a tree answered over the drive channel. */
function computer(tree: Record<string, Uint8Array | string[]>) {
  const state = { open: true, reads: 0, cut: Infinity };
  const client: DriveClient = new DriveClient({
    get open() {
      return state.open;
    },
    send(text) {
      const command = JSON.parse(text);
      const at = tree[command.path.join("/")];
      queueMicrotask(() => {
        if (command.op === "list")
          return client.receive(
            JSON.stringify({
              type: "entries",
              entries: (at as string[]).map((name) => {
                const child = tree[[...command.path, name].join("/")]!;
                return {
                  name,
                  isDir: Array.isArray(child),
                  size: Array.isArray(child) ? 0 : child.length,
                };
              }),
              write: false,
            }),
          );
        if (++state.reads > state.cut) {
          state.open = false;
          return client.close();
        }
        const { offset, length } = command;
        client.receive(
          JSON.stringify({
            type: "data",
            data: Buffer.from(at as Uint8Array)
              .subarray(offset, offset + length)
              .toString("base64"),
          }),
        );
      });
    },
  });
  return { client, state };
}
const big = Uint8Array.from(
  { length: DRIVE_CHUNK * 6 + 17 },
  (_, i) => i % 251,
);
const shared = {
  "": ["Photos"],
  Photos: ["2026", "note.txt"],
  "Photos/2026": ["big.bin", "empty.txt"],
  "Photos/2026/big.bin": big,
  "Photos/2026/empty.txt": new Uint8Array(),
  "Photos/note.txt": new Uint8Array([1, 2, 3]),
};
const go = (one: Copy, signal = new AbortController().signal) =>
  one.run(signal, () => undefined);

test("a whole folder is saved with its shape, and nothing here is overwritten", async () => {
  const { client } = computer(shared);
  const files = await sharedFilesIn(client, ["Photos"]);
  assert.deepEqual(
    files.map((file) => [...file.folder, file.path.at(-1)].join("/")),
    ["Photos/2026/big.bin", "Photos/2026/empty.txt", "Photos/note.txt"],
  );
  const home = new Folder("home");
  for (let round = 0; round < 2; round++)
    for (const one of saveCopies(files, () => client, asLocal(home)))
      assert.deepEqual(await go(one), { status: "done" });
  const photos = await home.getDirectoryHandle("Photos");
  const year = await photos.getDirectoryHandle("2026");
  assert.deepEqual(
    [...year.entries.keys()],
    ["big.bin", "empty.txt", "big (1).bin", "empty (1).txt"],
  );
  assert.deepEqual(year.entries.get("big (1).bin"), big);
  assert.deepEqual(
    [...photos.entries.keys()],
    ["2026", "note.txt", "note (1).txt"],
  );
});

test("a cut connection or a changed file leaves no part behind", async () => {
  const lost = computer(shared);
  lost.state.cut = 3;
  const home = new Folder("home");
  const file = [
    { path: ["Photos", "2026", "big.bin"], folder: [], size: big.length },
  ];
  const [cut] = saveCopies(file, () => lost.client, asLocal(home));
  assert.deepEqual(await go(cut!), { status: "interrupted" });
  assert.equal(home.entries.size, 0);
  const whole = computer(shared);
  const [longer] = saveCopies(
    [{ ...file[0]!, size: big.length + 5 }],
    () => whole.client,
    asLocal(home),
  );
  await assert.rejects(go(longer!), /changed while/);
  assert.equal(home.entries.size, 0);
  const abort = new AbortController();
  abort.abort();
  const [stopped] = saveCopies(file, () => whole.client, asLocal(home));
  assert.deepEqual(await go(stopped!, abort.signal), { status: "cancelled" });
  assert.equal(home.entries.size, 0);
});

test("a name from the computer that could lead elsewhere is never made here", async () => {
  const { client } = computer(shared);
  const home = new Folder("home");
  for (const bad of ["..", "a/b", "NUL", "x."]) {
    const [one] = saveCopies(
      [{ path: ["Photos", "note.txt"], folder: [bad], size: 3 }],
      () => client,
      asLocal(home),
    );
    assert.equal((await go(one!)).status, "failed", bad);
  }
  assert.equal(home.entries.size, 0);
});

test("a sent folder says where each file sits, and an older computer is not given it", async () => {
  const root = new Folder("Trip");
  root.entries.set("a.txt", new Uint8Array([1]));
  const inner = new Folder("Day 1");
  inner.entries.set("b.txt", new Uint8Array([2]));
  root.entries.set("Day 1", inner);
  const files = await filesIn(asLocal(root));
  assert.deepEqual(
    files.map(({ file, folder }) => [...folder, file.name].join("/")),
    ["Trip/a.txt", "Trip/Day 1/b.txt"],
  );
  const field = new File(["x"], "c.txt");
  Object.defineProperty(field, "webkitRelativePath", {
    value: "Trip/Day 2/c.txt",
  });
  assert.deepEqual(chosenFiles([field])[0]!.folder, ["Trip", "Day 2"]);

  const got: string[][] = [];
  const sender = {
    ready: true,
    folders: false,
    cancelUpload() {},
    async send(_: File, folder: string[]) {
      got.push(folder);
      return "done";
    },
  };
  const all = sendCopies(files, () => sender as unknown as FileSender);
  assert.equal((await go(all[1]!)).status, "failed");
  assert.deepEqual(got, []);
  sender.folders = true;
  assert.equal((await go(all[1]!)).status, "done");
  assert.deepEqual(got, [["Trip", "Day 1"]]);
});
