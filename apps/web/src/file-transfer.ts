// Sending files to the computer over the approved session's file channel (ADR 0031).
//
// The computer decides where a file is saved and whether it is accepted; this side only offers a name and a
// size, streams the bytes in small chunks with back-pressure, and ends with the file's SHA-256 so the
// computer can reject anything that did not arrive intact.

const CHUNK = 16 * 1024;
const HIGH_WATER = 4 * 1024 * 1024;
const BUFFER_DRAIN_TIMEOUT_MS = 30_000;

/** Incremental SHA-256: the browser's crypto API only hashes a whole buffer at once. */
export class Sha256 {
  private static readonly K = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
    0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);
  private h = new Uint32Array([
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
    0x1f83d9ab, 0x5be0cd19,
  ]);
  private block = new Uint8Array(64);
  private filled = 0;
  private length = 0;
  private w = new Uint32Array(64);

  update(data: Uint8Array): this {
    this.length += data.length;
    let offset = 0;
    if (this.filled) {
      const take = Math.min(64 - this.filled, data.length);
      this.block.set(data.subarray(0, take), this.filled);
      this.filled += take;
      offset = take;
      if (this.filled === 64) {
        this.compress(this.block);
        this.filled = 0;
      }
    }
    while (offset + 64 <= data.length) {
      this.compress(data.subarray(offset, offset + 64));
      offset += 64;
    }
    if (offset < data.length) {
      this.block.set(data.subarray(offset), 0);
      this.filled = data.length - offset;
    }
    return this;
  }

  hex(): string {
    const bits = this.length * 8;
    const pad = new Uint8Array((this.filled < 56 ? 56 : 120) - this.filled + 8);
    pad[0] = 0x80;
    const view = new DataView(pad.buffer);
    view.setUint32(pad.length - 8, Math.floor(bits / 0x100000000));
    view.setUint32(pad.length - 4, bits >>> 0);
    const copy = this.copy().update(pad);
    return Array.from(copy.h, (word) =>
      word.toString(16).padStart(8, "0"),
    ).join("");
  }

  copy(): Sha256 {
    const copy = Object.create(Sha256.prototype) as Sha256;
    return Object.assign(copy, this, {
      h: new Uint32Array(this.h),
      block: new Uint8Array(this.block),
      w: new Uint32Array(64),
    });
  }

  private compress(chunk: Uint8Array) {
    const w = this.w;
    const K = Sha256.K;
    for (let i = 0; i < 16; i += 1)
      w[i] =
        (chunk[i * 4]! << 24) |
        (chunk[i * 4 + 1]! << 16) |
        (chunk[i * 4 + 2]! << 8) |
        chunk[i * 4 + 3]!;
    for (let i = 16; i < 64; i += 1) {
      const a = w[i - 15]!;
      const b = w[i - 2]!;
      const s0 = ((a >>> 7) | (a << 25)) ^ ((a >>> 18) | (a << 14)) ^ (a >>> 3);
      const s1 =
        ((b >>> 17) | (b << 15)) ^ ((b >>> 19) | (b << 13)) ^ (b >>> 10);
      w[i] = (w[i - 16]! + s0 + w[i - 7]! + s1) | 0;
    }
    let [a, b, c, d, e, f, g, h] = this.h as unknown as number[] as [
      number,
      number,
      number,
      number,
      number,
      number,
      number,
      number,
    ];
    for (let i = 0; i < 64; i += 1) {
      const S1 =
        ((e >>> 6) | (e << 26)) ^
        ((e >>> 11) | (e << 21)) ^
        ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const t1 = (h + S1 + ch + K[i]! + w[i]!) | 0;
      const S0 =
        ((a >>> 2) | (a << 30)) ^
        ((a >>> 13) | (a << 19)) ^
        ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (S0 + maj) | 0;
      h = g;
      g = f;
      f = e;
      e = (d + t1) | 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) | 0;
    }
    const next = [a, b, c, d, e, f, g, h];
    for (let i = 0; i < 8; i += 1) this.h[i] = (this.h[i]! + next[i]!) | 0;
  }
}

/** Lets the page do what waits for it. A timer would add at least 4 ms each time, a third of the speed. */
function breath(): Promise<void> {
  return new Promise((resolve) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => {
      port1.close();
      resolve();
    };
    port2.postMessage(0);
  });
}

// The checksum at points along a file being sent. After a lost connection only the bytes since the last point are read
// again, instead of everything that arrived: a gigabyte took ten seconds, with the page standing still.
export const POINT_EVERY = 8 * 1024 * 1024;
const points = new WeakMap<File, { at: number; hash: Sha256 }[]>();
function notePoint(file: File, at: number, hash: Sha256): void {
  let list = points.get(file);
  if (!list) points.set(file, (list = []));
  if (at >= (list.at(-1)?.at ?? 0) + POINT_EVERY)
    list.push({ at, hash: hash.copy() });
}
/** The checksum of the file's first bytes, without holding up the page. */
async function hashOfStart(
  file: File,
  end: number,
  signal: AbortSignal,
): Promise<Sha256> {
  const near = points
    .get(file)
    ?.filter((point) => point.at <= end)
    .at(-1);
  const hash = near?.hash.copy() ?? new Sha256();
  let at = near?.at ?? 0;
  while (at < end && !signal.aborted) {
    const next = Math.min(end, at + 1024 * 1024);
    hash.update(new Uint8Array(await file.slice(at, next).arrayBuffer()));
    at = next;
    notePoint(file, at, hash);
    await breath();
  }
  return hash;
}

export type Transfer = {
  name: string;
  size: number;
  sent: number;
  status:
    | "waiting"
    | "sending"
    | "receiving"
    | "interrupted"
    | "done"
    | "failed"
    | "cancelled";
  note?: string;
  /** True for a file coming from the computer rather than going to it. */
  incoming?: boolean;
};

/** A file the person at the computer wants to send to this viewer. */
export type Offer = {
  id: number;
  name: string;
  size: number;
  transferId?: string;
};

// Without somewhere to stream to, a received file is held in memory until its checksum is verified, so the size is
// bounded. Browsers that can write to a file the person chooses (Chrome, Edge) have no such limit: bytes go to disk as
// they arrive, bounded memory, and the file only appears once the checksum matched.
export const MAX_RECEIVE = 512 * 1024 * 1024;
// If the disk falls this far behind the network, the transfer is stopped rather than growing memory without bound.
const MAX_PENDING_WRITE = 128 * 1024 * 1024;

type DiskSink = {
  write(data: BufferSource): Promise<void>;
  close(): Promise<void>;
  abort(): Promise<void>;
};
type Receiving = {
  offer: Offer;
  chunks: Uint8Array[];
  got: number;
  hash: Sha256;
  sink?: DiskSink;
  writes: Promise<void>;
  pending: number;
  writeFailed: boolean;
  /** Takes the finished file instead of the browser's download. */
  keep?: (file: Blob, name: string) => void;
  finishing?: boolean;
  committing?: boolean;
};

/** One partial download, owned by one live viewer grant, never persisted or global. */
export class DownloadResume {
  private partial: Receiving | null = null;
  private stopped = false;
  private declined = new Set<string>();
  has(offer: Offer): boolean {
    const part = this.partial;
    return Boolean(
      !this.stopped &&
      part &&
      offer.transferId &&
      part.offer.transferId === offer.transferId &&
      part.offer.name === offer.name &&
      part.offer.size === offer.size &&
      !part.writeFailed,
    );
  }
  refuses(offer: Offer): boolean {
    return (
      this.stopped ||
      Boolean(offer.transferId && this.declined.has(offer.transferId))
    );
  }
  reconcile(token: unknown) {
    if (this.partial?.offer.transferId !== token) this.clear();
  }
  keep(part: Receiving): boolean {
    if (
      this.stopped ||
      !part.offer.transferId ||
      part.got === 0 ||
      part.writeFailed ||
      part.committing
    )
      return false;
    this.clear();
    this.partial = part;
    return true;
  }
  take(offer: Offer): Receiving | null {
    if (!this.has(offer)) {
      this.clear();
      return null;
    }
    const part = this.partial!;
    this.partial = null;
    part.offer = offer;
    part.finishing = false;
    return part;
  }
  clear() {
    const part = this.partial;
    this.partial = null;
    if (part?.offer.transferId) {
      this.declined.add(part.offer.transferId);
      if (this.declined.size > 32)
        this.declined.delete(this.declined.values().next().value!);
    }
    void part?.sink?.abort().catch(() => {});
  }
  dispose() {
    this.stopped = true;
    this.clear();
  }
}
type SaveWindow = Window & {
  showSaveFilePicker?: (options?: {
    suggestedName?: string;
  }) => Promise<{ createWritable(): Promise<DiskSink> }>;
};

/** Asks where to save, and opens a stream to it. Null if this browser cannot, or the person declined. */
async function openDiskSink(name: string): Promise<DiskSink | null> {
  const host = globalThis as unknown as SaveWindow;
  const picker = host.showSaveFilePicker;
  if (!picker) return null;
  try {
    const handle = await picker.call(host, { suggestedName: name });
    return await handle.createWritable();
  } catch {
    return null;
  }
}

/** What the viewer says about the file being copied. `jobs` tells a file that waits from one that failed. */
export function transferLine(
  transfer: Transfer,
  jobs: readonly { name: string; status: string }[] = [],
): string {
  const percent = transfer.size
    ? Math.floor((transfer.sent / transfer.size) * 100)
    : 0;
  if (transfer.incoming) {
    if (transfer.status === "interrupted")
      return `Download interrupted: ${transfer.name}. Reconnect to resume or discard the partial copy.`;
    if (transfer.status === "receiving")
      return `Receiving ${transfer.name} · ${percent}%`;
    if (transfer.status === "done") return `Received ${transfer.name}`;
    if (transfer.status === "cancelled")
      return `Cancelled ${transfer.name}${transfer.note ? `. ${transfer.note}` : ""}`;
    return `Could not receive ${transfer.name}. ${transfer.note ?? ""}`;
  }
  if (transfer.status === "sending" || transfer.status === "waiting")
    return `Sending ${transfer.name} · ${percent}%`;
  if (transfer.status === "done")
    return `Sent ${transfer.name}${
      transfer.note && transfer.note !== transfer.name
        ? ` (saved as ${transfer.note})`
        : ""
    }`;
  if (transfer.status === "cancelled") return `Cancelled ${transfer.name}`;
  // The connection was lost under it: the list sends it again by itself.
  if (
    jobs.some((job) => job.status === "waiting" && job.name === transfer.name)
  )
    return `${transfer.name} waits for the connection`;
  return `Could not send ${transfer.name}. ${transfer.note ?? ""}`;
}

const REASONS: Record<string, string> = {
  "too-large": "The file is too large.",
  "session-full": "This session has received as much as it can.",
  busy: "Another file is still arriving there.",
  name: "That file name cannot be used there.",
  disk: "It could not be saved there.",
  paused: "Sharing is paused there.",
  incomplete: "It did not arrive intact and was discarded.",
  write: "It could not be saved there.",
  full: "There is not enough space left there.",
};

export class FileSender {
  ready = false;
  /** Whether the computer takes whole folders. */
  folders = false;
  maxFile = 0;
  private next = 1;
  private cancelled = false;
  private accepting = false;
  private generation = 0;
  private waiter: ((reply: Record<string, unknown>) => void) | null = null;
  private uploading: AbortController | null = null;
  private receiving: Receiving | null = null;

  constructor(
    private readonly channel: RTCDataChannel,
    private readonly changed: (transfer: Transfer | null) => void,
    private readonly readyChanged: (ready: boolean) => void,
    private readonly offered: (offer: Offer | null) => void = () => undefined,
    private readonly extras: {
      permissions?: (allowed: { files: boolean; recording: boolean }) => void;
      recordingDenied?: () => void;
      downloads?: DownloadResume;
    } = {},
  ) {
    channel.binaryType = "arraybuffer";
    channel.bufferedAmountLowThreshold = 1024 * 1024;
    channel.onmessage = (event) => {
      if (typeof event.data !== "string") {
        this.chunk(event.data);
        return;
      }
      let message: Record<string, unknown>;
      try {
        message = JSON.parse(event.data) as Record<string, unknown>;
      } catch {
        return;
      }
      if (message.t === "ready") {
        this.extras.downloads?.reconcile(message.downloadTransferId);
        this.ready = true;
        this.folders = message.folders === true;
        this.maxFile = Number(message.maxFile) || 0;
        // Hosts that predate recording only open this channel for files.
        const files = message.files !== false;
        this.readyChanged(files);
        this.extras.permissions?.({
          files,
          recording: message.recording === true,
        });
      } else if (message.t === "recording") {
        if (message.denied === true) this.extras.recordingDenied?.();
      } else if (message.t === "send") {
        const id = Number(message.id);
        const name = typeof message.name === "string" ? message.name : "";
        const size = Number(message.size);
        // The computer's own ids are even; anything else is not a valid offer.
        if (
          Number.isSafeInteger(id) &&
          id % 2 === 0 &&
          id > 0 &&
          id <= 0xffffffff &&
          name &&
          name.length <= 255 &&
          Number.isSafeInteger(size) &&
          size >= 0 &&
          size <= 2 * 1024 * 1024 * 1024
        ) {
          const transferId =
            typeof message.transferId === "string" &&
            /^[a-f0-9]{32}$/.test(message.transferId)
              ? message.transferId
              : undefined;
          const offer = {
            id,
            name,
            size,
            ...(transferId ? { transferId } : {}),
          };
          if (this.extras.downloads?.refuses(offer))
            this.decline(offer, "cancelled");
          else this.offered(offer);
        }
      } else if (message.t === "end" && this.receiving) {
        void this.finishReceive(message);
      } else if (
        message.t === "cancel" &&
        this.receiving &&
        message.id === this.receiving.offer.id
      ) {
        this.stopReceive("cancelled", "It was stopped there.");
      } else if (message.t === "cancel" && !this.waiter) {
        this.offered(null);
      } else if (message.t === "paused") {
        this.cancelled = true;
        this.uploading?.abort();
        this.extras.downloads?.clear();
        if (this.receiving)
          this.stopReceive("cancelled", "Sharing is paused there.");
        this.waiter?.(message);
      } else if (
        message.t === "failed" &&
        this.receiving &&
        message.id === this.receiving.offer.id
      ) {
        this.stopReceive(
          "failed",
          message.reason === "resume"
            ? "The file changed there. Ask for it to be sent again."
            : "It could not be sent from there.",
        );
      } else this.waiter?.(message);
    };
    channel.onclose = () => {
      this.ready = false;
      const part = this.receiving;
      const kept = part && !this.cancelled && this.extras.downloads?.keep(part);
      this.cancelled = true;
      this.generation++;
      if (!kept) void part?.sink?.abort().catch(() => undefined);
      if (part)
        this.changed({
          incoming: true,
          name: part.offer.name,
          size: part.offer.size,
          sent: part.got,
          status: kept ? "interrupted" : "failed",
          note: kept
            ? "Reconnect and choose Resume download."
            : "Connection closed; the partial copy was discarded.",
        });
      this.receiving = null;
      this.uploading?.abort();
      this.waiter?.({ t: "failed", reason: "closed" });
      this.readyChanged(false);
    };
  }

  /** Stops the file being sent; one being received goes on. */
  cancelUpload() {
    this.uploading?.abort();
    this.waiter?.({ t: "cancel" });
  }

  cancel() {
    this.cancelled = true;
    this.uploading?.abort();
    this.generation++;
    this.extras.downloads?.clear();
    this.waiter?.({ t: "cancel" });
    if (this.receiving) {
      if (this.channel.readyState === "open")
        this.channel.send(
          JSON.stringify({ t: "cancel", id: this.receiving.offer.id }),
        );
      this.stopReceive("cancelled");
    }
  }

  /** Tells the computer that this viewer started or stopped recording, so its sharing window can say so. */
  announceRecording(on: boolean) {
    if (this.channel.readyState === "open")
      this.channel.send(JSON.stringify({ t: "recording", on }));
  }

  /**
   * Takes a file the computer offered. Large files stream to a file the person chooses (where the browser allows it);
   * others are held in memory, checked, then saved through the browser. Either way nothing is kept unless it is intact.
   */
  async accept(offer: Offer, keep?: (file: Blob, name: string) => void) {
    this.offered(null);
    if (
      this.receiving ||
      this.accepting ||
      this.channel.readyState !== "open"
    ) {
      this.decline(offer, "busy");
      return;
    }
    this.cancelled = false;
    const generation = this.generation;
    const resume = this.extras.downloads?.take(offer);
    if (resume) {
      resume.keep = keep;
      this.receiving = resume;
      await resume.writes;
      if (this.generation !== generation || this.receiving !== resume) return;
      if (resume.writeFailed) {
        this.stopReceive("failed", "The partial copy could not be saved.");
        this.decline(offer, "write");
        return;
      }
      this.channel.send(
        JSON.stringify({
          t: "accept",
          id: offer.id,
          resume: { offset: resume.got, sha256: resume.hash.hex() },
        }),
      );
      this.changed({
        incoming: true,
        name: offer.name,
        size: offer.size,
        sent: resume.got,
        status: "receiving",
      });
      return;
    }
    let sink: DiskSink | undefined;
    if (offer.size > MAX_RECEIVE) {
      // Must be asked for while the click that chose Save is still fresh.
      this.accepting = true;
      sink = (await openDiskSink(offer.name)) ?? undefined;
      this.accepting = false;
      if (this.generation !== generation) {
        void sink?.abort().catch(() => {});
        return;
      }
      if (!sink) {
        this.decline(offer, "too-large");
        this.changed({
          incoming: true,
          name: offer.name,
          size: offer.size,
          sent: 0,
          status: "failed",
          note: "Files over 512 MB need Chrome or Edge, and a place to save them.",
        });
        return;
      }
      if (this.receiving || this.channel.readyState !== "open") {
        await sink.abort().catch(() => undefined);
        this.decline(offer, "busy");
        return;
      }
    }
    this.receiving = {
      offer,
      keep,
      chunks: [],
      got: 0,
      hash: new Sha256(),
      sink,
      writes: Promise.resolve(),
      pending: 0,
      writeFailed: false,
    };
    this.channel.send(JSON.stringify({ t: "accept", id: offer.id }));
    this.changed({
      incoming: true,
      name: offer.name,
      size: offer.size,
      sent: 0,
      status: "receiving",
    });
  }

  decline(offer: Offer, reason = "declined") {
    this.extras.downloads?.clear();
    this.offered(null);
    if (this.channel.readyState === "open")
      this.channel.send(JSON.stringify({ t: "reject", id: offer.id, reason }));
  }

  private chunk(data: unknown) {
    const receiving = this.receiving;
    if (
      !receiving ||
      receiving.finishing ||
      !(data instanceof ArrayBuffer) ||
      data.byteLength <= 4
    )
      return;
    const view = new DataView(data);
    if (view.getUint32(0) !== receiving.offer.id) return;
    const bytes = new Uint8Array(data, 4);
    if (receiving.got + bytes.length > receiving.offer.size) {
      this.channel.send(
        JSON.stringify({ t: "failed", id: receiving.offer.id, reason: "size" }),
      );
      this.stopReceive("failed", "More arrived than was announced.");
      return;
    }
    if (receiving.sink) {
      const sink = receiving.sink;
      receiving.pending += bytes.length;
      if (receiving.pending > MAX_PENDING_WRITE) {
        this.channel.send(
          JSON.stringify({
            t: "failed",
            id: receiving.offer.id,
            reason: "write",
          }),
        );
        void sink.abort().catch(() => undefined);
        this.stopReceive(
          "failed",
          "The disk could not keep up and nothing was saved.",
        );
        return;
      }
      receiving.writes = receiving.writes
        .then(() => sink.write(bytes))
        .then(() => {
          receiving.pending -= bytes.length;
        })
        .catch(() => {
          receiving.writeFailed = true;
        });
    } else receiving.chunks.push(bytes);
    receiving.hash.update(bytes);
    receiving.got += bytes.length;
    this.changed({
      incoming: true,
      name: receiving.offer.name,
      size: receiving.offer.size,
      sent: receiving.got,
      status: "receiving",
    });
  }

  private async finishReceive(message: Record<string, unknown>) {
    const receiving = this.receiving;
    if (!receiving || receiving.finishing || message.id !== receiving.offer.id)
      return;
    receiving.finishing = true;
    const intact =
      receiving.got === receiving.offer.size &&
      typeof message.sha256 === "string" &&
      receiving.hash.hex() === message.sha256.toLowerCase();
    if (receiving.sink) await receiving.writes;
    if (
      this.receiving !== receiving ||
      this.cancelled ||
      this.channel.readyState !== "open"
    )
      return;
    if (!intact || receiving.writeFailed) {
      // A streamed file is only a temporary swap file until it is closed; stopping aborts it and leaves nothing behind.
      this.channel.send(
        JSON.stringify({
          t: "failed",
          id: receiving.offer.id,
          reason: intact ? "write" : "incomplete",
        }),
      );
      this.stopReceive("failed", "It did not arrive intact and was discarded.");
      return;
    }
    if (receiving.sink) {
      try {
        receiving.committing = true;
        await receiving.sink.close();
      } catch {
        this.channel.send(
          JSON.stringify({
            t: "failed",
            id: receiving.offer.id,
            reason: "write",
          }),
        );
        this.stopReceive("failed", "The file could not be saved.");
        return;
      }
    } else if (receiving.keep) {
      receiving.keep(
        new Blob(receiving.chunks as BlobPart[]),
        receiving.offer.name,
      );
    } else {
      const url = URL.createObjectURL(new Blob(receiving.chunks as BlobPart[]));
      const link = document.createElement("a");
      link.href = url;
      link.download = receiving.offer.name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
    }
    if (
      this.receiving !== receiving ||
      this.cancelled ||
      this.channel.readyState !== "open"
    )
      return;
    this.channel.send(JSON.stringify({ t: "done", id: receiving.offer.id }));
    this.changed({
      incoming: true,
      name: receiving.offer.name,
      size: receiving.offer.size,
      sent: receiving.offer.size,
      status: "done",
      note: receiving.offer.name,
    });
    this.receiving = null;
  }

  private stopReceive(status: "failed" | "cancelled", note?: string) {
    const receiving = this.receiving;
    this.receiving = null;
    // A half-written streamed file is thrown away; the swap file never becomes the real one.
    void receiving?.sink?.abort().catch(() => undefined);
    if (receiving)
      this.changed({
        incoming: true,
        name: receiving.offer.name,
        size: receiving.offer.size,
        sent: receiving.got,
        status,
        note,
      });
  }

  private reply(): Promise<Record<string, unknown>> {
    return new Promise((resolve) => {
      this.waiter = resolve;
    });
  }

  /** Sends a file, carrying on from where an interrupted attempt stopped if the computer kept the start of it. */
  async send(
    file: File,
    folder: string[] = [],
    progress?: (transfer: Transfer) => void,
  ): Promise<Transfer["status"]> {
    if (this.uploading) return "failed";
    const upload = new AbortController();
    this.uploading = upload;
    try {
      return await this.upload(file, false, upload.signal, folder, progress);
    } finally {
      this.uploading = null;
      this.waiter = null;
    }
  }

  private bufferedAmountLow(signal: AbortSignal): Promise<boolean> {
    return new Promise((resolve) => {
      const finish = (drained: boolean) => {
        clearTimeout(timer);
        signal.removeEventListener("abort", abort);
        this.channel.onbufferedamountlow = null;
        resolve(drained);
      };
      const abort = () => finish(false);
      const timer = setTimeout(abort, BUFFER_DRAIN_TIMEOUT_MS);
      this.channel.onbufferedamountlow = () => finish(true);
      signal.addEventListener("abort", abort, { once: true });
      if (signal.aborted || this.channel.readyState !== "open") abort();
      else if (this.channel.bufferedAmount <= HIGH_WATER) finish(true);
    });
  }

  private async upload(
    file: File,
    fresh: boolean,
    signal: AbortSignal,
    folder: string[],
    progress?: (transfer: Transfer) => void,
  ): Promise<Transfer["status"]> {
    const id = this.next;
    this.next += 2;
    const state: Transfer = {
      name: file.name,
      size: file.size,
      sent: 0,
      status: "waiting",
    };
    const show = (patch: Partial<Transfer>): Transfer["status"] => {
      Object.assign(state, patch);
      this.changed({ ...state });
      progress?.({ ...state });
      return state.status;
    };
    if (!this.ready || this.channel.readyState !== "open")
      return show({
        status: "failed",
        note: "File transfer is not available.",
      });
    if (this.maxFile && file.size > this.maxFile)
      return show({ status: "failed", note: REASONS["too-large"] });
    const cancelOffer = () => {
      if (this.channel.readyState !== "open") return;
      try {
        this.channel.send(JSON.stringify({ t: "cancel", id }));
      } catch {
        // A closing or saturated channel may refuse the cancellation message.
        // The viewer still stops reading and queuing file data.
      }
    };
    const stopped = () => {
      if (this.channel.readyState !== "open") {
        return show({ status: "failed", note: "The file connection closed." });
      }
      cancelOffer();
      return show({ status: "cancelled" });
    };
    show({});
    this.channel.send(
      JSON.stringify({
        t: "offer",
        id,
        name: file.name,
        size: file.size,
        ...(fresh ? { fresh: true } : {}),
        ...(folder.length ? { folder } : {}),
      }),
    );
    const answer = await this.reply();
    if (signal.aborted) return stopped();
    if (answer.t !== "accept" || answer.id !== id)
      return show({
        status: answer.t === "cancel" ? "cancelled" : "failed",
        note:
          REASONS[String(answer.reason ?? "")] ??
          (answer.t === "cancel" ? undefined : "It was not accepted there."),
      });
    let hash = new Sha256();
    let from = 0;
    const kept = answer.resume as
      { offset?: number; sha256?: string } | undefined;
    if (kept && !fresh) {
      const offset = Number(kept.offset);
      if (Number.isInteger(offset) && offset > 0 && offset < file.size) {
        // The computer kept the start of this file. Carry on from there only if its copy is exactly this
        // file's first bytes; otherwise ask it to throw the part away and begin again.
        const check = await hashOfStart(file, offset, signal);
        if (signal.aborted) return stopped();
        if (check.hex() === String(kept.sha256 ?? "").toLowerCase()) {
          hash = check;
          from = offset;
          state.sent = offset;
          show({ note: "Resuming" });
        } else {
          cancelOffer();
          return this.upload(file, true, signal, folder, progress);
        }
      } else if (kept) {
        cancelOffer();
        return this.upload(file, true, signal, folder, progress);
      }
    }
    show({ status: "sending" });
    const reader = file.slice(from).stream().getReader();
    let pending = new Uint8Array(0);
    let stalled = false;
    let rested = performance.now();
    let shown = 0;
    const flush = async (bytes: Uint8Array) => {
      const frame = new Uint8Array(4 + bytes.length);
      new DataView(frame.buffer).setUint32(0, id);
      frame.set(bytes, 4);
      if (signal.aborted) return;
      if (
        this.channel.bufferedAmount > HIGH_WATER &&
        !(await this.bufferedAmountLow(signal))
      ) {
        stalled = !signal.aborted && this.channel.readyState === "open";
        return;
      }
      if (signal.aborted || this.channel.readyState !== "open") return;
      this.channel.send(frame);
      hash.update(bytes);
      state.sent += bytes.length;
      notePoint(file, state.sent, hash);
      // Ten times a second is enough to see it move; each time redraws the page.
      if (performance.now() - shown >= 100) {
        shown = performance.now();
        show({});
      }
      // The picture, mouse and keyboard get their turn between pieces.
      if (performance.now() - rested >= 12) {
        await breath();
        rested = performance.now();
      }
    };
    try {
      while (
        !signal.aborted &&
        !stalled &&
        this.channel.readyState === "open"
      ) {
        const { value, done } = await reader.read();
        if (done) break;
        let chunk = value;
        if (pending.length) {
          const joined = new Uint8Array(pending.length + chunk.length);
          joined.set(pending);
          joined.set(chunk, pending.length);
          chunk = joined;
          pending = new Uint8Array(0);
        }
        let offset = 0;
        while (chunk.length - offset >= CHUNK) {
          await flush(chunk.subarray(offset, offset + CHUNK));
          offset += CHUNK;
          if (signal.aborted || stalled) break;
        }
        pending = chunk.slice(offset);
      }
      if (!signal.aborted && !stalled && pending.length) await flush(pending);
    } finally {
      reader.releaseLock?.();
    }
    if (signal.aborted || this.channel.readyState !== "open") return stopped();
    if (stalled) {
      cancelOffer();
      return show({
        status: "failed",
        note: "The connection stopped sending file data. Try again.",
      });
    }
    show({});
    const finished = this.reply();
    this.channel.send(JSON.stringify({ t: "end", id, sha256: hash.hex() }));
    const result = await finished;
    if (signal.aborted) return stopped();
    if (result.t === "done")
      return show({
        status: "done",
        sent: file.size,
        note: String(result.name ?? ""),
      });
    return show({
      status: "failed",
      note:
        REASONS[String(result.reason ?? "")] ?? "The transfer did not finish.",
    });
  }
}
