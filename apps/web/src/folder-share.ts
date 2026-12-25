// A folder on this device shared with the computer as a drive (ADR 0072, roadmap M4). The person picked the folder
// with the browser's own folder picker, so this page can reach that folder and nothing else; it answers the computer's
// requests to list a folder or read part of a file. Read-only unless the person ticked "Let the computer change files
// here" (and the browser granted read-write): then it also saves files the computer sends, and deletes, renames
// (same folder) and makes folders when the computer asks. Everything the computer sends is checked first.

export const MAX_DEPTH = 32;
export const MAX_ENTRIES = 10_000;
export const MAX_READ = 1024 * 1024;
export const MAX_PIECE = 64 * 1024;
/** The largest file the computer sends (its `MAX_UPLOAD`). */
export const MAX_WRITE = 256 * 1024 * 1024;
/** Files being saved at once; more are answered "busy" and the computer tries again. */
const MAX_WRITES = 4;
const PIECE_HEADER = 12;

const RESERVED = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/i;

/** A name Windows allows (the computer checks the same rules). */
export function validName(name: string): boolean {
  const stem = name.split(".")[0] ?? "";
  return (
    name.length > 0 &&
    name.length <= 255 &&
    name !== "." &&
    name !== ".." &&
    !name.endsWith(".") &&
    !name.endsWith(" ") &&
    // eslint-disable-next-line no-control-regex
    !/[\u0000-\u001f\u007f/\\:*?"<>|]/.test(name) &&
    !RESERVED.test(stem)
  );
}

export function validPath(path: unknown): path is string[] {
  return (
    Array.isArray(path) &&
    path.length <= MAX_DEPTH &&
    path.every((segment) => typeof segment === "string" && validName(segment))
  );
}

/** A read piece: id, offset (both big-endian), then the bytes. */
export function piece(
  id: number,
  offset: number,
  bytes: Uint8Array,
): ArrayBuffer {
  const out = new Uint8Array(PIECE_HEADER + bytes.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, id);
  view.setBigUint64(4, BigInt(offset));
  out.set(bytes, PIECE_HEADER);
  return out.buffer;
}

type Directory = FileSystemDirectoryHandle & {
  values(): AsyncIterable<FileSystemDirectoryHandle | FileSystemFileHandle>;
};

type Request =
  | { op: "list"; id: number; path: string[] }
  | { op: "read"; id: number; path: string[]; offset: number; length: number }
  | { op: "write"; id: number; path: string[]; size: number }
  | { op: "commit"; id: number }
  | { op: "delete"; id: number; path: string[] }
  | { op: "rename"; id: number; path: string[]; to: string }
  | { op: "mkdir"; id: number; path: string[] };

/** The computer's request, checked, or null. */
export function parseRequest(text: string): Request | null {
  let value: Record<string, unknown>;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  const id = value.id;
  if (
    !Number.isInteger(id) ||
    (id as number) < 0 ||
    (id as number) > 0xffffffff
  )
    return null;
  const keys = Object.keys(value).length;
  if (value.op === "commit" && keys === 2)
    return { op: "commit", id: id as number };
  if (!validPath(value.path)) return null;
  // Changes name something inside the folder, never the folder itself.
  const named = value.path.length > 0;
  if (
    value.op === "write" &&
    keys === 4 &&
    named &&
    Number.isSafeInteger(value.size) &&
    (value.size as number) >= 0 &&
    (value.size as number) <= MAX_WRITE
  )
    return {
      op: "write",
      id: id as number,
      path: value.path,
      size: value.size as number,
    };
  if ((value.op === "delete" || value.op === "mkdir") && keys === 3 && named)
    return { op: value.op, id: id as number, path: value.path };
  if (
    value.op === "rename" &&
    keys === 4 &&
    named &&
    typeof value.to === "string" &&
    validName(value.to)
  )
    return {
      op: "rename",
      id: id as number,
      path: value.path,
      to: value.to,
    };
  if (value.op === "list" && keys === 3)
    return { op: "list", id: id as number, path: value.path };
  if (
    value.op === "read" &&
    keys === 5 &&
    Number.isSafeInteger(value.offset) &&
    (value.offset as number) >= 0 &&
    Number.isInteger(value.length) &&
    (value.length as number) > 0 &&
    (value.length as number) <= MAX_READ
  )
    return {
      op: "read",
      id: id as number,
      path: value.path,
      offset: value.offset as number,
      length: value.length as number,
    };
  return null;
}

/** What became of the drive on the computer ("ended": the computer closed it without being asked to). */
export type FolderStatus =
  { letter: string | null } | "unavailable" | "paused" | "ended";

export type FolderTransport = {
  sendText(text: string): void;
  sendBinary(data: ArrayBuffer): void;
};

/** A piece of a file being saved: id, offset (both big-endian), then the bytes; or null. */
export function parsePiece(
  data: ArrayBuffer,
): { id: number; offset: number; bytes: Uint8Array } | null {
  if (
    data.byteLength < PIECE_HEADER ||
    data.byteLength > PIECE_HEADER + MAX_PIECE
  )
    return null;
  const view = new DataView(data);
  const offset = view.getBigUint64(4);
  if (offset > BigInt(MAX_WRITE)) return null;
  return {
    id: view.getUint32(0),
    offset: Number(offset),
    bytes: new Uint8Array(data, PIECE_HEADER),
  };
}

type Writable = FileSystemWritableFileStream;

/** A file the computer is sending: its pieces must arrive in order and fill exactly `size` bytes. */
type Saving = {
  size: number;
  received: number;
  failed: boolean;
  /** Why opening it failed, if it did. */
  error?: string;
  /** Every step on this file, in order: opening it, each piece, then the commit. */
  chain: Promise<Writable | null>;
};

/** Answers the computer's requests from the picked folder; at most four at a time, the rest wait their turn. */
export class FolderShare {
  private running = 0;
  private waiting: Request[] = [];
  private closed = false;
  private saving = new Map<number, Saving>();

  /** `write`: the person allowed changes and the browser granted read-write on `root`. */
  constructor(
    private readonly root: FileSystemDirectoryHandle,
    private readonly transport: FolderTransport,
    private readonly write = false,
  ) {}

  /** The first message on the channel: whether the computer may change files here. A computer that predates
   * read-write ignores it and shows the folder read-only. */
  start(): void {
    if (!this.closed)
      this.transport.sendText(
        JSON.stringify({ op: "share", write: this.write }),
      );
  }

  /** The computer's word on the drive: its letter once connected, that it could not connect, or that it is away while
   * the computer is locked (its letter follows again after the unlock). */
  onStatus: (status: FolderStatus) => void = () => undefined;

  receive(text: string): void {
    if (this.closed) return;
    if (text === '{"op":"paused"}') {
      this.drop();
      this.onStatus("paused");
      return;
    }
    if (text.includes('"op":"ready"') || text.includes('"op":"unavailable"')) {
      try {
        const status = JSON.parse(text) as { op?: unknown; letter?: unknown };
        if (status.op === "unavailable") this.onStatus("unavailable");
        else if (status.op === "ready")
          this.onStatus({
            letter:
              typeof status.letter === "string" &&
              /^[A-Z]:$/.test(status.letter)
                ? status.letter
                : null,
          });
      } catch {
        // Not a status message.
      }
      return;
    }
    const request = parseRequest(text);
    if (!request) return;
    // A file's pieces follow its write at once, so writes and commits are handled now, not queued.
    if (request.op === "write") return this.open(request);
    if (request.op === "commit") return this.commit(request.id);
    this.waiting.push(request);
    this.next();
  }

  /** A piece of a file the computer is saving here. */
  receiveBinary(data: ArrayBuffer): void {
    if (this.closed) return;
    const piece = parsePiece(data);
    const saving = piece && this.saving.get(piece.id);
    if (!piece || !saving || saving.failed) return;
    if (
      piece.offset !== saving.received ||
      piece.offset + piece.bytes.length > saving.size
    ) {
      // Out of order or past the announced size: the commit will be refused.
      saving.failed = true;
      return;
    }
    saving.received += piece.bytes.length;
    const bytes = piece.bytes.slice();
    saving.chain = saving.chain.then(async (writable) => {
      if (!writable || saving.failed) return writable;
      try {
        await writable.write({
          type: "write",
          position: piece.offset,
          data: bytes,
        });
      } catch {
        saving.failed = true;
      }
      return writable;
    });
  }

  close(): void {
    this.closed = true;
    this.drop();
  }

  /** Forgets what the computer had asked for: it is no longer waiting for any of it. */
  private drop(): void {
    this.waiting = [];
    // A file being saved when sharing ends is dropped, like an unplugged drive: the browser discards its copy.
    for (const saving of this.saving.values())
      void saving.chain.then((writable) =>
        writable?.abort().catch(() => undefined),
      );
    this.saving.clear();
  }

  private open(request: { id: number; path: string[]; size: number }) {
    if (!this.write) return this.reply(request.id, "denied");
    if (this.saving.has(request.id) || this.saving.size >= MAX_WRITES)
      return this.reply(request.id, "busy");
    const saving: Saving = {
      size: request.size,
      received: 0,
      failed: false,
      chain: Promise.resolve(null),
    };
    saving.chain = (async () => {
      try {
        const parent = await this.directory(request.path.slice(0, -1));
        const handle = await parent.getFileHandle(request.path.at(-1)!, {
          create: true,
        });
        // The browser writes to its own copy and swaps it in on close, so a half-sent file never replaces one.
        return await handle.createWritable({ keepExistingData: false });
      } catch (error) {
        saving.failed = true;
        saving.error = reason(error);
        return null;
      }
    })();
    this.saving.set(request.id, saving);
  }

  private commit(id: number) {
    const saving = this.saving.get(id);
    if (!saving) return this.reply(id, "invalid");
    this.saving.delete(id);
    void saving.chain.then(async (writable) => {
      if (!writable || saving.failed || saving.received !== saving.size) {
        await writable?.abort().catch(() => undefined);
        return this.reply(id, saving.error ?? (writable ? "invalid" : "busy"));
      }
      try {
        await writable.close();
        this.done(id);
      } catch (error) {
        this.reply(id, reason(error));
      }
    });
  }

  private reply(id: number, error: string) {
    if (!this.closed) this.transport.sendText(JSON.stringify({ id, error }));
  }

  private done(id: number) {
    if (!this.closed)
      this.transport.sendText(JSON.stringify({ id, done: true }));
  }

  private next() {
    while (this.running < 4 && this.waiting.length) {
      const request = this.waiting.shift()!;
      this.running++;
      void this.answer(request).finally(() => {
        this.running--;
        this.next();
      });
    }
  }

  private async answer(request: Request) {
    try {
      if (
        request.op === "delete" ||
        request.op === "rename" ||
        request.op === "mkdir"
      ) {
        if (!this.write) return this.reply(request.id, "denied");
        const parent = await this.directory(request.path.slice(0, -1));
        const name = request.path.at(-1)!;
        if (request.op === "mkdir")
          await parent.getDirectoryHandle(name, { create: true });
        else if (request.op === "delete")
          // Not recursive: a folder goes only once it is empty here too.
          await parent.removeEntry(name);
        else {
          const handle = await parent
            .getFileHandle(name)
            .catch(() => parent.getDirectoryHandle(name));
          const move = (handle as { move?: (name: string) => Promise<void> })
            .move;
          if (!move) return this.reply(request.id, "denied");
          await move.call(handle, request.to);
        }
        return this.done(request.id);
      }
      if (request.op === "write" || request.op === "commit") return;
      if (request.op === "list") {
        const directory = (await this.directory(request.path)) as Directory;
        const entries: {
          name: string;
          dir: boolean;
          size: number;
          modified: number;
        }[] = [];
        for await (const handle of directory.values()) {
          if (entries.length >= MAX_ENTRIES) break;
          if (!validName(handle.name)) continue;
          if (handle.kind === "directory")
            entries.push({
              name: handle.name,
              dir: true,
              size: 0,
              modified: 0,
            });
          else {
            const file = await (handle as FileSystemFileHandle).getFile();
            entries.push({
              name: handle.name,
              dir: false,
              size: file.size,
              modified: file.lastModified,
            });
          }
        }
        // One message at most 240 KB (the connection's limit is 256 KiB): a very full folder shows fewer entries.
        let text = JSON.stringify({ id: request.id, entries });
        while (text.length > 240_000 && entries.length) {
          entries.length = Math.floor(entries.length * 0.9);
          text = JSON.stringify({ id: request.id, entries });
        }
        if (!this.closed) this.transport.sendText(text);
        return;
      }
      const parent = await this.directory(request.path.slice(0, -1));
      const name = request.path[request.path.length - 1];
      if (!name) throw new DOMException("", "TypeMismatchError");
      const file = await (await parent.getFileHandle(name)).getFile();
      const end = Math.min(file.size, request.offset + request.length);
      for (let at = request.offset; at < end && !this.closed; at += MAX_PIECE) {
        const bytes = new Uint8Array(
          await file.slice(at, Math.min(end, at + MAX_PIECE)).arrayBuffer(),
        );
        this.transport.sendBinary(piece(request.id, at, bytes));
      }
      if (request.offset >= file.size && !this.closed)
        this.transport.sendText(
          JSON.stringify({ id: request.id, error: "invalid" }),
        );
    } catch (error) {
      this.reply(request.id, reason(error));
    }
  }

  private async directory(path: string[]): Promise<FileSystemDirectoryHandle> {
    let directory = this.root;
    for (const segment of path)
      directory = await directory.getDirectoryHandle(segment);
    return directory;
  }
}

/** The computer's word for why something failed here. */
function reason(error: unknown): string {
  const name = error instanceof DOMException ? error.name : "";
  return name === "NotFoundError" || name === "TypeMismatchError"
    ? "missing"
    : name === "NotAllowedError" ||
        name === "SecurityError" ||
        name === "InvalidModificationError" ||
        name === "NoModificationAllowedError"
      ? "denied"
      : "busy";
}
