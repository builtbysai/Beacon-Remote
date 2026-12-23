// A folder on this device shared with the computer as a drive (ADR 0072, roadmap M4). The person picked the folder
// with the browser's own folder picker, so this page can reach that folder and nothing else; it answers the computer's
// requests to list a folder or read part of a file. Read-only: nothing here writes.

export const MAX_DEPTH = 32;
export const MAX_ENTRIES = 10_000;
export const MAX_READ = 1024 * 1024;
export const MAX_PIECE = 64 * 1024;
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
  | { op: "read"; id: number; path: string[]; offset: number; length: number };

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
  if (!validPath(value.path)) return null;
  if (value.op === "list" && Object.keys(value).length === 3)
    return { op: "list", id: id as number, path: value.path };
  if (
    value.op === "read" &&
    Object.keys(value).length === 5 &&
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

export type FolderTransport = {
  sendText(text: string): void;
  sendBinary(data: ArrayBuffer): void;
};

/** Answers the computer's requests from the picked folder; at most four at a time, the rest wait their turn. */
export class FolderShare {
  private running = 0;
  private waiting: Request[] = [];
  private closed = false;

  constructor(
    private readonly root: FileSystemDirectoryHandle,
    private readonly transport: FolderTransport,
  ) {}

  /** The computer's word on the drive: its letter once connected, or that it could not connect. */
  onStatus: (status: { letter: string | null } | "unavailable") => void = () =>
    undefined;

  receive(text: string): void {
    if (this.closed) return;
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
    this.waiting.push(request);
    this.next();
  }

  close(): void {
    this.closed = true;
    this.waiting = [];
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
      if (this.closed) return;
      const name = error instanceof DOMException ? error.name : "";
      const reason =
        name === "NotFoundError" || name === "TypeMismatchError"
          ? "missing"
          : name === "NotAllowedError" || name === "SecurityError"
            ? "denied"
            : "busy";
      this.transport.sendText(
        JSON.stringify({ id: request.id, error: reason }),
      );
    }
  }

  private async directory(path: string[]): Promise<FileSystemDirectoryHandle> {
    let directory = this.root;
    for (const segment of path)
      directory = await directory.getDirectoryHandle(segment);
    return directory;
  }
}
