// What goes into the file list: files and folders chosen on this device, and files and folders of the computer's shared
// folder. Names from the other side are checked before anything is made here, and nothing is ever overwritten.
import { DRIVE_CHUNK, type DriveClient, readBlock } from "./drive-client.js";
import type { Copy, Outcome } from "./file-queue.js";
import type { FileSender } from "./file-transfer.js";
import { GoogleDrive } from "./google-drive.js";
import { MAX_DEPTH, validName } from "./folder-share.js";

export type LocalFile = { file: File; folder: string[] };
export type SharedFile = { path: string[]; folder: string[]; size: number };
/** A folder on this device, as the browser's folder picker gives it. */
export type LocalFolder = Omit<FileSystemDirectoryHandle, "values"> & {
  values(): AsyncIterable<FileSystemDirectoryHandle | FileSystemFileHandle>;
  requestPermission?(options: { mode: "readwrite" }): Promise<PermissionState>;
};

export const MAX_FILES = 10_000;
/** Without a folder to write to, a file is held in memory until it is complete. */
const MAX_IN_MEMORY = 512 * 1024 * 1024;
/** Reads under way at once, so a distant computer is not asked for one piece per round trip. */
const READS = 12;
const tooMany = () =>
  new Error(
    `That is more than ${MAX_FILES.toLocaleString("en")} files. Choose a smaller folder.`,
  );
const tooDeep = () => new Error("That folder has too many folders inside.");

/** Files from a file or folder field; a folder's files say where they sit in it. */
export function chosenFiles(list: Iterable<File>): LocalFile[] {
  const files = Array.from(list, (file) => ({
    file,
    folder: (file.webkitRelativePath || "").split("/").slice(0, -1),
  }));
  if (files.length > MAX_FILES) throw tooMany();
  return files;
}

/** Files and folders dropped on the page. The list is only readable during the drop, so it is taken at once. */
export function droppedFiles(data: DataTransfer): Promise<LocalFile[]> {
  const plain = Array.from(data.files);
  const entries = Array.from(data.items ?? [])
    .filter((item) => item.kind === "file")
    .map((item) => item.webkitGetAsEntry?.() ?? null);
  if (!entries.length || entries.some((entry) => entry === null))
    return Promise.resolve(plain.map((file) => ({ file, folder: [] })));
  const out: LocalFile[] = [];
  const walk = async (entry: FileSystemEntry, folder: string[]) => {
    if (folder.length > MAX_DEPTH) throw tooDeep();
    if (entry.isFile) {
      if (out.length >= MAX_FILES) throw tooMany();
      const file = await new Promise<File>((resolve, reject) =>
        (entry as FileSystemFileEntry).file(resolve, reject),
      );
      out.push({ file, folder });
      return;
    }
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    for (;;) {
      // The browser gives a folder in parts; an empty part is the end.
      const part = await new Promise<FileSystemEntry[]>((resolve, reject) =>
        reader.readEntries(resolve, reject),
      );
      if (!part.length) return;
      for (const child of part) await walk(child, [...folder, entry.name]);
    }
  };
  return (async () => {
    for (const entry of entries) await walk(entry!, []);
    return out;
  })();
}

/** Every file of a folder on this device. */
export async function filesIn(
  root: LocalFolder,
  folder: string[] = [root.name],
  out: LocalFile[] = [],
): Promise<LocalFile[]> {
  if (folder.length > MAX_DEPTH) throw tooDeep();
  for await (const handle of root.values()) {
    if (handle.kind === "directory")
      await filesIn(
        handle as unknown as LocalFolder,
        [...folder, handle.name],
        out,
      );
    else {
      if (out.length >= MAX_FILES) throw tooMany();
      out.push({ file: await handle.getFile(), folder });
    }
  }
  return out;
}

/** Every file of a folder in the computer's shared folder. */
export async function sharedFilesIn(
  client: DriveClient,
  path: string[],
  folder: string[] = path.slice(-1),
  out: SharedFile[] = [],
): Promise<SharedFile[]> {
  if (path.length >= MAX_DEPTH) throw tooDeep();
  for (const entry of await client.list(path)) {
    if (entry.isDir)
      await sharedFilesIn(
        client,
        [...path, entry.name],
        [...folder, entry.name],
        out,
      );
    else {
      if (out.length >= MAX_FILES) throw tooMany();
      out.push({ path: [...path, entry.name], folder, size: entry.size });
    }
  }
  return out;
}

export function sendCopies(
  files: LocalFile[],
  sender: () => FileSender | null,
): Copy[] {
  return files.map(({ file, folder }) => ({
    direction: "up",
    name: file.name,
    folder,
    size: file.size,
    async run(signal, progress): Promise<Outcome> {
      const current = sender();
      if (!current?.ready) return { status: "interrupted" };
      if (folder.length && !current.folders)
        return {
          status: "failed",
          note: "That computer needs a newer Beacon Remote to receive folders.",
        };
      const stop = () => current.cancelUpload();
      signal.addEventListener("abort", stop, { once: true });
      let note: string | undefined;
      try {
        const status = await current.send(file, folder, (transfer) => {
          note = transfer.note;
          progress(transfer.sent);
        });
        if (status === "done")
          return {
            status,
            note: note && note !== file.name ? `Saved as ${note}` : undefined,
          };
        if (!current.ready) return { status: "interrupted" };
        // Cancelled, and not from here: the person at the computer paused.
        return {
          status: "failed",
          note:
            status === "cancelled"
              ? "Sharing is paused on the computer."
              : note,
        };
      } finally {
        signal.removeEventListener("abort", stop);
      }
    },
  }));
}

type Sink = {
  write(bytes: Uint8Array): Promise<void>;
  finish(): Promise<void>;
  discard(): Promise<void>;
};

async function has(folder: LocalFolder, name: string): Promise<boolean> {
  try {
    await folder.getFileHandle(name);
    return true;
  } catch (error) {
    // A folder of that name is in the way just as much.
    return (error as DOMException).name !== "NotFoundError";
  }
}

/** A new file in a folder of this device; "name (1).ext" if the name is taken. */
async function folderSink(
  root: LocalFolder,
  folder: string[],
  name: string,
): Promise<Sink> {
  let at = root;
  for (const part of folder)
    at = (await at.getDirectoryHandle(part, {
      create: true,
    })) as unknown as LocalFolder;
  const dot = name.lastIndexOf(".");
  const [stem, extension] =
    dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  let free = name;
  for (let n = 1; await has(at, free); n++) {
    if (n > 9999) throw new Error("That folder has too many copies already.");
    free = `${stem} (${n})${extension}`;
  }
  const handle = await at.getFileHandle(free, { create: true });
  const stream = await handle.createWritable();
  return {
    write: (bytes) => stream.write(bytes as Uint8Array<ArrayBuffer>),
    finish: () => stream.close(),
    async discard() {
      await stream.abort().catch(() => undefined);
      await at.removeEntry(free).catch(() => undefined);
    },
  };
}

/** The browser's own download, for browsers that cannot write to a chosen folder. */
function downloadSink(name: string, size: number): Sink {
  if (size > MAX_IN_MEMORY)
    throw new Error(
      "Files over 512 MB need a folder to save to. Use Chrome or Edge and choose one.",
    );
  const parts: Uint8Array[] = [];
  return {
    async write(bytes) {
      parts.push(bytes);
    },
    async finish() {
      const url = URL.createObjectURL(
        new Blob(parts as Uint8Array<ArrayBuffer>[]),
      );
      const link = document.createElement("a");
      link.href = url;
      link.download = name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
    },
    async discard() {
      parts.length = 0;
    },
  };
}

export function saveCopies(
  files: SharedFile[],
  drive: () => DriveClient | null,
  into: LocalFolder | GoogleDrive | null,
): Copy[] {
  return files.map(({ path, folder, size }) => {
    const name = path[path.length - 1]!;
    return {
      direction: "down",
      name,
      folder,
      size,
      async run(signal, progress): Promise<Outcome> {
        const client = drive();
        if (!client?.connected) return { status: "interrupted" };
        if (![...folder, name].every(validName))
          return {
            status: "failed",
            note: "This device cannot use that name.",
          };
        const sink =
          into instanceof GoogleDrive
            ? await into.sink(folder, name, size, signal)
            : into
              ? await folderSink(into, folder, name)
              : downloadSink(name, size);
        try {
          const waiting: Promise<Uint8Array>[] = [];
          let asked = 0;
          let done = 0;
          while (done < size && !signal.aborted) {
            while (waiting.length < READS && asked < size) {
              const length = Math.min(DRIVE_CHUNK, size - asked);
              const read = readBlock(client, path, asked, length);
              // Looked at in order below; a later one failing first must not count as unhandled.
              read.catch(() => undefined);
              waiting.push(read);
              asked += length;
            }
            const bytes = await waiting.shift()!;
            await sink.write(bytes);
            done += bytes.length;
            progress(done);
          }
          if (signal.aborted) {
            await sink.discard();
            return { status: "cancelled" };
          }
          await sink.finish();
          return into instanceof GoogleDrive
            ? { status: "done", note: "Saved to Google Drive" }
            : { status: "done" };
        } catch (error) {
          await sink.discard();
          if (!client.connected) return { status: "interrupted" };
          throw error;
        }
      },
    };
  });
}
