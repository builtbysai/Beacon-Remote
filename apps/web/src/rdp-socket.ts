// Remote Desktop in the page (ADR 0129). IronRDP's web client speaks to a WebSocket; here that is one connection of the
// tunnel lane, which the computer ends in TLS to the device. The computer's first answer carries the device's
// certificate: it is held until the owner has said that it is the right device, so that nothing of their sign-in leaves
// the page for a device they have not recognised.
import type { PagePort } from "./page-port.js";

/** The length of the DER message these bytes begin, once enough of it is there; null to wait; -1 for none. */
export function derLength(bytes: Uint8Array): number | null {
  if (bytes.length < 2) return null;
  if (bytes[0] !== 0x30) return -1;
  const first = bytes[1]!;
  if (first < 0x80) return 2 + first;
  const count = first & 0x7f;
  if (count === 0 || count > 3) return -1;
  if (bytes.length < 2 + count) return null;
  let length = 0;
  for (let index = 0; index < count; index++)
    length = length * 256 + bytes[2 + index]!;
  return 2 + count + length;
}

/** One DER element: its tag, where its content begins and where it ends. */
function element(bytes: Uint8Array, at: number) {
  const tag = bytes[at];
  const first = bytes[at + 1];
  if (tag === undefined || first === undefined) return null;
  let start = at + 2;
  let length = first;
  if (first >= 0x80) {
    const count = first & 0x7f;
    if (count === 0 || count > 3) return null;
    length = 0;
    for (let index = 0; index < count; index++) {
      const byte = bytes[start + index];
      if (byte === undefined) return null;
      length = length * 256 + byte;
    }
    start += count;
  }
  const end = start + length;
  return end <= bytes.length ? { tag, start, end } : null;
}

/** The device's certificate in the computer's answer; null when the answer says something went wrong. */
export function certificateOf(answer: Uint8Array): Uint8Array | null {
  const whole = element(answer, 0);
  if (!whole || whole.tag !== 0x30) return null;
  for (let at = whole.start; at < whole.end;) {
    const field = element(answer, at);
    if (!field) return null;
    // [1] is an error, [7] the certificates: a SEQUENCE of OCTET STRINGs, the device's own first.
    if (field.tag === 0xa1) return null;
    if (field.tag === 0xa7) {
      const list = element(answer, field.start);
      const first = list && element(answer, list.start);
      if (!list || list.tag !== 0x30 || !first || first.tag !== 0x04)
        return null;
      return answer.slice(first.start, first.end);
    }
    at = field.end;
  }
  return null;
}

/** A certificate as a person can compare it: the first 16 bytes of its SHA-256, in pairs. */
export async function fingerprint(certificate: Uint8Array): Promise<string> {
  const hash = new Uint8Array(
    await crypto.subtle.digest("SHA-256", certificate.slice()),
  );
  return [...hash.slice(0, 16)]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join(" ");
}

/**
 * What the WebSocket that IronRDP opens becomes. `check` gets the device's certificate before anything of the connection
 * goes on, and says whether it may.
 */
export class RdpSocket extends EventTarget {
  readonly CONNECTING = 0;
  readonly OPEN = 1;
  readonly CLOSING = 2;
  readonly CLOSED = 3;
  readonly protocol = "";
  readonly extensions = "";
  binaryType: BinaryType = "arraybuffer";
  readyState = 0;
  private answered = false;
  private held = new Uint8Array(0);

  constructor(
    readonly url: string,
    private readonly port: PagePort,
    private readonly check: (
      certificate: Uint8Array | null,
    ) => Promise<boolean>,
  ) {
    super();
    port.onopen = () => {
      if (this.readyState !== 0) return;
      this.readyState = 1;
      this.dispatchEvent(new Event("open"));
    };
    port.onmessage = ({ data }) => this.arrived(new Uint8Array(data));
    port.onclose = ({ code, reason }) => this.ended(code, reason);
  }

  get bufferedAmount() {
    return this.port.bufferedAmount;
  }

  send(data: ArrayBuffer | ArrayBufferView | string) {
    if (this.readyState !== 1) return;
    this.port.send(
      typeof data === "string" ? new TextEncoder().encode(data) : data,
    );
  }

  close() {
    if (this.readyState >= 2) return;
    this.readyState = 2;
    this.port.close();
  }

  private arrived(bytes: Uint8Array) {
    if (this.answered) return this.deliver(bytes);
    const joined = new Uint8Array(this.held.length + bytes.length);
    joined.set(this.held);
    joined.set(bytes, this.held.length);
    this.held = joined;
    const length = derLength(joined);
    if (length === null || (length > 0 && joined.length < length)) return;
    if (length < 0) return this.close();
    this.answered = true;
    const answer = joined.slice(0, length);
    const rest = joined.slice(length);
    this.held = new Uint8Array(0);
    void this.check(certificateOf(answer)).then(
      (allowed) => {
        if (!allowed || this.readyState !== 1) return this.close();
        this.deliver(answer);
        if (rest.length) this.deliver(rest);
      },
      () => this.close(),
    );
  }

  private deliver(bytes: Uint8Array) {
    if (this.readyState !== 1) return;
    this.dispatchEvent(
      new MessageEvent("message", { data: bytes.slice().buffer }),
    );
  }

  private ended(code: number, reason: string) {
    if (this.readyState === 3) return;
    this.readyState = 3;
    // What a CloseEvent carries, also where there is no CloseEvent.
    this.dispatchEvent(
      Object.assign(new Event("close"), {
        code,
        reason,
        wasClean: code === 1000,
      }),
    );
  }
}

const PREFIX = "wss://beacon-rdp.invalid/";
const waiting = new Map<string, () => RdpSocket>();
let real: typeof WebSocket | null = null;
let counted = 0;

/**
 * An address for IronRDP to open: the one WebSocket it opens there is `make()`. Every other address is an ordinary
 * WebSocket. Call `done()` once the connection is over.
 */
export function routed(make: () => RdpSocket) {
  const url = `${PREFIX}${++counted}`;
  waiting.set(url, make);
  if (!real) {
    const Real = (real = globalThis.WebSocket);
    const Routed = function (url: string | URL, protocols?: string | string[]) {
      const own = waiting.get(String(url));
      if (own) {
        waiting.delete(String(url));
        return own();
      }
      return new Real(url, protocols);
    } as unknown as typeof WebSocket;
    Object.assign(Routed, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
    Routed.prototype = Real.prototype;
    globalThis.WebSocket = Routed;
  }
  return {
    url,
    done() {
      waiting.delete(url);
      if (!waiting.size && real) {
        globalThis.WebSocket = real;
        real = null;
      }
    },
  };
}
