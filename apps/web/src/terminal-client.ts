// The terminal's channel (ADR 0080): what is typed goes out as binary, what the shell says comes back as binary, and
// everything else is a small JSON message. The computer keeps at most 256 KB under way until this page has shown it.
const CHUNK = 16 * 1024;
/** Shown output is confirmed in steps, not once for every message. */
const CONFIRM = 32 * 1024;

export type TerminalState =
  "started" | "waiting" | "failed" | "closed" | { exited: number };

export class TerminalClient {
  /** Shows output and calls back once it is on screen. */
  output: (bytes: Uint8Array, shown: () => void) => void = (_, shown) =>
    shown();
  state: (state: TerminalState) => void = () => {};
  private unconfirmed = 0;
  private closed = false;
  private size: { cols: number; rows: number } | null = null;

  constructor(private readonly channel: RTCDataChannel) {
    channel.binaryType = "arraybuffer";
    channel.onmessage = ({ data }) => {
      if (data instanceof ArrayBuffer) {
        this.output(new Uint8Array(data), () => this.shown(data.byteLength));
        return;
      }
      let body: { type?: unknown; code?: unknown };
      try {
        body = JSON.parse(String(data)) as typeof body;
      } catch {
        return;
      }
      if (body.type === "exited")
        this.state({ exited: Number.isInteger(body.code) ? +body.code! : 0 });
      else if (
        body.type === "started" ||
        body.type === "waiting" ||
        body.type === "failed"
      )
        this.state(body.type);
    };
    channel.onopen = () => this.askAgain();
    channel.onclose = () => {
      if (this.closed) return;
      this.closed = true;
      this.state("closed");
    };
  }
  /** Starts a shell of this size, also after the last one ended. */
  start(cols: number, rows: number) {
    this.size = { cols, rows };
    this.unconfirmed = 0;
    this.askAgain();
  }
  resize(cols: number, rows: number) {
    if (this.size?.cols === cols && this.size.rows === rows) return;
    this.size = { cols, rows };
    this.tell({ type: "size", cols, rows });
  }
  type(text: string) {
    this.typeBytes(new TextEncoder().encode(text));
  }
  typeBytes(bytes: Uint8Array) {
    if (this.channel.readyState !== "open") return;
    for (let at = 0; at < bytes.length; at += CHUNK)
      this.channel.send(bytes.slice(at, at + CHUNK));
  }
  close() {
    this.closed = true;
    this.channel.close();
  }
  private askAgain() {
    if (this.size) this.tell({ type: "start", ...this.size });
  }
  private shown(bytes: number) {
    this.unconfirmed += bytes;
    if (this.unconfirmed < CONFIRM) return;
    this.tell({ type: "seen", bytes: this.unconfirmed });
    this.unconfirmed = 0;
  }
  private tell(message: object) {
    if (this.channel.readyState === "open")
      this.channel.send(JSON.stringify(message));
  }
}
