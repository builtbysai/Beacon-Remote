// The terminal's channel (ADR 0080): what is typed goes out as binary, what the shell says comes back as binary, and
// everything else is a small JSON message. The computer keeps at most 256 KB under way until this page has shown it.
const CHUNK = 16 * 1024;
/** Shown output is confirmed in steps, not once for every message. */
const CONFIRM = 32 * 1024;

export type TerminalState =
  | "started"
  // A terminal that ran on alone after a lost connection, taken up again (ADR 0080, item 9).
  | "resumed"
  | "waiting"
  | "failed"
  | "closed"
  | { exited: number };

/** Whether this terminal finishes its work if the connection ends, and for how long at most, as the computer said. */
export type Finishing = { on: boolean; minutes: number };

export class TerminalClient {
  /** Shows output and calls back once it is on screen. */
  output: (bytes: Uint8Array, shown: () => void) => void = (_, shown) =>
    shown();
  state: (state: TerminalState) => void = () => {};
  finishing: (finishing: Finishing) => void = () => {};
  private unconfirmed = 0;
  private finish: Finishing | null = null;
  private closed = false;
  private size: { cols: number; rows: number } | null = null;

  constructor(private readonly channel: RTCDataChannel) {
    channel.binaryType = "arraybuffer";
    channel.onmessage = ({ data }) => {
      if (data instanceof ArrayBuffer) {
        this.output(new Uint8Array(data), () => this.shown(data.byteLength));
        return;
      }
      let body: {
        type?: unknown;
        code?: unknown;
        on?: unknown;
        minutes?: unknown;
      };
      try {
        body = JSON.parse(String(data)) as typeof body;
      } catch {
        return;
      }
      if (body.type === "exited")
        this.state({ exited: Number.isInteger(body.code) ? +body.code! : 0 });
      else if (body.type === "finishing")
        this.finishing({
          on: body.on === true,
          minutes: Number.isInteger(body.minutes) ? +body.minutes! : 0,
        });
      else if (
        body.type === "started" ||
        body.type === "resumed" ||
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
  /**
   * Let it finish: if the connection ends, the shell takes no more input and runs until its command ends or the time
   * passes. Asked for again with every start, so a new shell keeps the choice.
   */
  letFinish(on: boolean, minutes = 30) {
    this.finish = on ? { on, minutes } : null;
    this.tell({ type: "finish", on, minutes });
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
  /** Ends the shell now. Said first, so the computer never takes it for a lost connection and lets it run on. */
  close() {
    this.closed = true;
    this.tell({ type: "close" });
    this.channel.close();
  }
  private askAgain() {
    if (this.size)
      this.tell({
        type: "start",
        ...this.size,
        ...(this.finish ? { finish: true, minutes: this.finish.minutes } : {}),
      });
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
