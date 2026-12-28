import assert from "node:assert/strict";
import { test } from "node:test";
import { ApiError, type api } from "../src/api.js";
import { driveCopy, GoogleDrive } from "../src/google-drive.js";

const MB = 1024 * 1024;

/** Google's side: folders, one upload at a time, and trouble when told so. */
function google() {
  const folders: { id: string; name: string; parent?: string }[] = [];
  const files: { name: string; parent: string; bytes: Uint8Array }[] = [];
  let open: { name: string; parent: string; size: number } | null = null;
  let kept: number[][] = [];
  let have = 0;
  const seen: string[] = [];
  const trouble: (Response | "lost" | "cut")[] = [];
  let tokens = 0;
  const error = (status: number, reason: string) =>
    Response.json({ error: { errors: [{ reason }] } }, { status });
  const send = (async (to: string, init: RequestInit = {}) => {
    const url = new URL(to);
    const method = init.method ?? "GET";
    const headers = new Headers(init.headers);
    seen.push(`${method} ${headers.get("Content-Range") ?? url.pathname}`);
    if (url.host === "session.test") {
      if (method === "DELETE") {
        open = null;
        return new Response(null, { status: 204 });
      }
      const range = headers.get("Content-Range")!;
      const next = range.startsWith("bytes */") ? undefined : trouble.shift();
      if (next === "lost") throw new TypeError("network");
      if (next instanceof Response) return next;
      if (!range.startsWith("bytes */")) {
        const from = Number(/^bytes (\d+)-/.exec(range)![1]);
        assert.equal(from, have, "a piece starts where Google has it up to");
        const body = init.body as Uint8Array;
        // "cut": the connection broke after part of the piece had arrived.
        const taken = next === "cut" ? body.subarray(0, 256 * 1024) : body;
        kept.push([...taken.subarray(0, 4), taken.length]);
        have += taken.length;
        if (next === "cut") throw new TypeError("network");
      }
      if (have === open!.size) {
        files.push({
          name: open!.name,
          parent: open!.parent,
          bytes: new Uint8Array(have),
        });
        return Response.json({ id: "file" });
      }
      return new Response(null, {
        status: 308,
        headers: have ? { Range: `bytes=0-${have - 1}` } : {},
      });
    }
    if (headers.get("Authorization") !== `Bearer token-${tokens}`)
      return error(401, "authError");
    if (method === "GET") {
      const query = url.searchParams.get("q")!;
      const name = /^name='((?:\\.|[^'])*)'/
        .exec(query)![1]!
        .replace(/\\(.)/g, "$1");
      const parent = /'([^']+)' in parents/.exec(query)?.[1];
      return Response.json({
        files: folders.filter((f) => f.name === name && f.parent === parent),
      });
    }
    const said = JSON.parse(String(init.body)) as {
      name: string;
      parents?: string[];
    };
    if (url.searchParams.get("uploadType")) {
      const next = trouble.shift();
      if (next instanceof Response) return next;
      open = {
        name: said.name,
        parent: said.parents![0]!,
        size: Number(headers.get("X-Upload-Content-Length")),
      };
      kept = [];
      have = 0;
      return new Response("{}", {
        headers: { Location: "https://session.test/one" },
      });
    }
    if (said.name.endsWith(".empty")) {
      files.push({
        name: said.name,
        parent: said.parents![0]!,
        bytes: new Uint8Array(),
      });
      return Response.json({ id: "file" });
    }
    const id = `folder-${folders.length + 1}`;
    folders.push({ id, name: said.name, parent: said.parents?.[0] });
    return Response.json({ id });
  }) as typeof fetch;
  let gone = false;
  const ask = (async (path: string) => {
    assert.equal(path, "drive/token");
    if (gone) throw new ApiError(409);
    return { token: `token-${++tokens}`, expiresInSeconds: 3600 };
  }) as typeof api;
  const waits: number[] = [];
  const drive = new GoogleDrive(ask, send, async (ms) => void waits.push(ms));
  return {
    drive,
    folders,
    files,
    seen,
    trouble,
    waits,
    error,
    pieces: () => kept,
    left: () => open !== null,
    expire: () => void tokens++,
    disconnect: () => void (gone = true),
  };
}
const bytes = (size: number) =>
  new Uint8Array(size).map((_, index) => index & 255);
const run = (drive: GoogleDrive, file: Blob, name = "a.bin") =>
  driveCopy(file, name, drive).run(
    new AbortController().signal,
    () => undefined,
  );

test("a file goes up in pieces under Beacon Remote, and folders are made once", async () => {
  const g = google();
  assert.equal((await run(g.drive, new Blob([bytes(20 * MB)]))).status, "done");
  assert.deepEqual(
    g.pieces().map((piece) => piece[4]! / MB),
    [8, 8, 4],
  );
  const inside = await g.drive.sink(["Bob's", "x"], "b", 3);
  await inside.write(bytes(3));
  await inside.finish();
  assert.equal((await run(g.drive, new Blob([]), "c.empty")).status, "done");
  assert.deepEqual(
    g.folders.map((folder) => folder.name),
    ["Beacon Remote", "Bob's", "x"],
  );
  assert.deepEqual(
    g.files.map((file) => [file.name, file.parent, file.bytes.length]),
    [
      ["a.bin", "folder-1", 20 * MB],
      ["b", "folder-3", 3],
      ["c.empty", "folder-1", 0],
    ],
  );
  // A second page finds the same folder.
  const again = new GoogleDrive(
    (async () => ({ token: "token-1", expiresInSeconds: 3600 })) as typeof api,
    g.drive["send"],
  );
  await run(again, new Blob([bytes(1)]));
  assert.equal(g.folders.length, 3);
});

test("a lost piece goes on from where Google has it", async () => {
  const g = google();
  g.trouble.push(
    undefined as never,
    "cut",
    "lost",
    g.error(503, "backendError"),
  );
  assert.equal((await run(g.drive, new Blob([bytes(9 * MB)]))).status, "done");
  assert.equal(g.files[0]!.bytes.length, 9 * MB);
  assert.equal(
    g.pieces().reduce((sum, piece) => sum + piece[4]!, 0),
    9 * MB,
    "nothing is stored twice",
  );
  assert.ok(g.waits.length >= 3);
});

test("a token that ran out is renewed; a Drive that was disconnected says so", async () => {
  const g = google();
  await run(g.drive, new Blob([bytes(5)]));
  g.expire();
  assert.equal((await run(g.drive, new Blob([bytes(5)]))).status, "done");
  g.expire();
  g.disconnect();
  await assert.rejects(run(g.drive, new Blob([bytes(5)])), /Connect Google/);
});

test("a full Drive says so, and what never comes back gives up", async () => {
  const g = google();
  await run(g.drive, new Blob([bytes(5)]));
  g.trouble.push(g.error(403, "storageQuotaExceeded"));
  g.trouble.push(g.error(403, "storageQuotaExceeded"));
  await assert.rejects(run(g.drive, new Blob([bytes(5)])), /Drive is full/);
  g.trouble.push(undefined as never, ...Array<"lost">(20).fill("lost"));
  await assert.rejects(run(g.drive, new Blob([bytes(5)])), /did not answer/);
  assert.equal(g.left(), false, "the unfinished upload is taken back");
  assert.equal(g.files.length, 1);
});

test("what is stopped before the end never appears in Drive", async () => {
  const g = google();
  const sink = await g.drive.sink([], "a", 9 * MB);
  await sink.write(bytes(9 * MB));
  assert.equal(g.files.length, 0);
  await sink.discard();
  assert.equal(g.left(), false);
  assert.equal(g.files.length, 0);
});
