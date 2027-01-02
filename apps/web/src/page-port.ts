// One connection through the tunnel lane (ADR 0082) that ends in this page, not in the installed app. It looks like a
// WebSocket to a library that wants one. The messages are described in port_wire.rs.
const OPEN = 1;
/** Like OPEN, for Remote Desktop: the computer does the encryption to the device (ADR 0129). */
export const OPEN_RDP = 7;
const DATA = 2;
const CREDIT = 3;
const END = 4;
const CLOSE = 5;
const OPENED = 6;
/** Bytes under way at most, the same number as on the computer. */
const WINDOW = 256 * 1024;
const CHUNK = 16 * 1024;

export type PortEnd = "" | "refused" | "locked" | "too-many" | "lost";
const REASONS: PortEnd[] = ["", "refused", "locked", "too-many"];

export class PagePort {
  readonly protocol = "";
  binaryType = "arraybuffer";
  readyState: "connecting" | "open" | "closed" = "connecting";
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: ArrayBuffer }) => void) | null = null;
  onclose: ((event: { code: number; reason: PortEnd }) => void) | null = null;
  onerror: (() => void) | null = null;
  private credit = WINDOW;
  private waiting: Uint8Array[] = [];

  constructor(
    host: string,
    port: number,
    private readonly tell: (kind: number, payload: Uint8Array) => boolean,
    private readonly gone: () => void,
    opening = OPEN,
  ) {
    const name = new TextEncoder().encode(host);
    const target = new Uint8Array(2 + name.length);
    new DataView(target.buffer).setUint16(0, port);
    target.set(name, 2);
    // Said later, so that whoever asked can listen first.
    if (!tell(opening, target)) queueMicrotask(() => this.end("lost"));
  }

  /** What has not left yet, as a WebSocket says it. */
  get bufferedAmount() {
    return this.waiting.reduce((sum, part) => sum + part.length, 0);
  }

  send(data: ArrayBuffer | ArrayBufferView) {
    if (this.readyState !== "open") return;
    // A copy: the caller goes on using its buffer.
    const bytes = ArrayBuffer.isView(data)
      ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice()
      : new Uint8Array(data).slice();
    if (bytes.length) this.waiting.push(bytes);
    this.flush();
  }
  close() {
    if (this.readyState === "closed") return;
    this.tell(CLOSE, Uint8Array.of(0));
    this.end("");
  }
  /** Why it ended; "" for an ordinary end. */
  ended: PortEnd = "";

  /** What the computer said about this connection. */
  take(kind: number, payload: Uint8Array<ArrayBuffer>) {
    if (this.readyState === "closed") return;
    if (kind === OPENED && this.readyState === "connecting") {
      this.readyState = "open";
      this.onopen?.();
    } else if (kind === DATA) {
      this.onmessage?.({ data: payload.slice().buffer });
      const taken = new Uint8Array(4);
      new DataView(taken.buffer).setUint32(0, payload.length);
      this.tell(CREDIT, taken);
    } else if (kind === CREDIT && payload.length === 4) {
      const bytes = new DataView(
        payload.buffer,
        payload.byteOffset,
        4,
      ).getUint32(0);
      this.credit = Math.min(WINDOW, this.credit + bytes);
      this.flush();
    } else if (kind === END) this.close();
    else if (kind === CLOSE) this.end(REASONS[payload[0] ?? 0] ?? "");
  }
  /** The lane went away. */
  lose() {
    this.end("lost");
  }

  private flush() {
    while (this.credit > 0 && this.waiting.length) {
      const first = this.waiting[0]!;
      const size = Math.min(first.length, this.credit, CHUNK);
      if (!this.tell(DATA, first.subarray(0, size))) return;
      this.credit -= size;
      if (size === first.length) this.waiting.shift();
      else this.waiting[0] = first.subarray(size);
    }
  }
  private end(reason: PortEnd) {
    if (this.readyState === "closed") return;
    this.readyState = "closed";
    this.waiting = [];
    this.ended = reason;
    this.gone();
    // Never from within close(), as with a WebSocket.
    queueMicrotask(() =>
      this.onclose?.({ code: reason ? 1006 : 1000, reason }),
    );
  }
}
