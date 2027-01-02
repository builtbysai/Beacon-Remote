// Tunnels to ports (ADR 0082). The installed app on this PC opens the port and talks to this page over a WebSocket on
// 127.0.0.1; this page passes its messages to the computer's channel and back. A message is a connection's number (u32,
// big endian), a kind and what belongs to it. The number's highest byte tells this page's tunnels apart.
import { OPEN_RDP, PagePort } from "./page-port.js";

const OPEN = 1;
const CLOSE = 5;
const REFUSED = 1;
const LOCKED = 2;
const TOO_MANY = 3;
/** The app waits this long for the page, and the browser may ask the person first. */
const APP_WAIT = 120_000;
const SLOW = 12_000;
/** The connections that end in this page itself have the last of the 256 numbers. */
const PAGE = 255;

export type Tunnel = {
  slot: number;
  host: string;
  port: number;
  /** The port on this PC, once it is open. */
  local: number | null;
  /** "slow": the app has not answered for a while. "ended": it never did. "closed": it answered, then stopped. */
  state: "opening" | "slow" | "open" | "ended" | "closed";
  problem: "" | "refused" | "locked" | "too-many";
};

/** The same rule as on the computer: a name or an address, nothing else. */
export function validTarget(host: string, port: number) {
  return (
    /^[A-Za-z0-9.:_-]{1,253}$/.test(host) &&
    Number.isInteger(port) &&
    port >= 1 &&
    port <= 65535
  );
}

/** Ports that never hold a web page: file sharing, mail, SSH, databases, Remote Desktop, VNC. */
const NO_PAGE = new Set([
  21, 22, 23, 25, 139, 445, 1433, 3306, 3389, 5432, 5900, 6379,
]);
/** The program at this end of a tunnel is Beacon Remote for Windows or Android. */
export const canTunnel = (agent = navigator.userAgent) =>
  /Windows NT|Android/.test(agent);
export const isAndroid = (agent = navigator.userAgent) => /Android/.test(agent);

/**
 * What "Open page" opens; null if the tunnel is not open or not a page. On Android the app shows it over this page: Chrome
 * freezes a tab one minute after another one covers it, and the tunnel with it.
 */
export function pageAt(
  { port, local }: Pick<Tunnel, "port" | "local">,
  agent = navigator.userAgent,
) {
  if (!local || NO_PAGE.has(port)) return null;
  const secure = port === 443 || port === 8443;
  return isAndroid(agent)
    ? `beaconremote://tunnel?page=${local}&secure=${secure ? 1 : 0}`
    : `${secure ? "https" : "http"}://127.0.0.1:${local}/`;
}

type Running = Tunnel & {
  socket: WebSocket | null;
  timers: Set<ReturnType<typeof setTimeout>>;
  /** The connections that the app has open (their number without the slot). */
  connections: Set<number>;
};

const message = (id: number, kind: number, payload: Uint8Array) => {
  const bytes = new Uint8Array(5 + payload.length);
  new DataView(bytes.buffer).setUint32(0, id);
  bytes[4] = kind;
  bytes.set(payload, 5);
  return bytes;
};

export class PortTunnels {
  /** Called with a fresh list after every change. */
  changed: (tunnels: Tunnel[]) => void = () => {};
  private tunnels = new Map<number, Running>();
  private channel: RTCDataChannel | null = null;
  private pages = new Map<number, PagePort>();
  private lastPage = 0;

  constructor(
    private readonly openLink: (link: string) => void = (link) =>
      window.location.assign(link),
  ) {}

  /** The computer's channel, or null while there is none; the tunnels stay and use the next one. */
  attach(channel: RTCDataChannel | null) {
    if (this.channel) this.channel.onmessage = this.channel.onclose = null;
    this.channel = channel;
    // What went through the old channel is lost, so those connections end.
    for (const tunnel of this.tunnels.values()) {
      for (const id of tunnel.connections) this.refuse(tunnel, id, 0);
      tunnel.connections.clear();
    }
    for (const page of [...this.pages.values()]) page.lose();
    if (!channel) return;
    channel.binaryType = "arraybuffer";
    channel.onmessage = ({ data }) => {
      if (data instanceof ArrayBuffer) this.fromComputer(data);
    };
    channel.onclose = () => this.attach(null);
  }

  /** A connection that ends in this page. It ends with the lane, too. */
  page(host: string, port: number, rdp = false): PagePort {
    if (!validTarget(host, port)) throw new Error("Not a device and port");
    const id = (this.lastPage = (this.lastPage % 0xffffff) + 1);
    const outer = ((PAGE << 24) | id) >>> 0;
    const page = new PagePort(
      host,
      port,
      (kind, payload) => this.toComputer(message(outer, kind, payload)),
      () => this.pages.delete(id),
      rdp ? OPEN_RDP : undefined,
    );
    this.pages.set(id, page);
    return page;
  }

  /** Must be called from a click: it opens the installed app. */
  open(host: string, port: number) {
    if (!validTarget(host, port)) return;
    let slot = 0;
    while (this.tunnels.has(slot)) slot++;
    if (slot >= PAGE) return;
    const tunnel: Running = {
      slot,
      host,
      port,
      local: null,
      state: "opening",
      problem: "",
      socket: null,
      timers: new Set(),
      connections: new Set(),
    };
    this.tunnels.set(slot, tunnel);
    const secret = btoa(
      String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32))),
    )
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
    const meet = [
      ...crypto
        .getRandomValues(new Uint16Array(3))
        .map((n) => 20000 + (n % 29000)),
    ];
    this.openLink(
      `beaconremote://tunnel?meet=${meet.join("-")}&secret=${secret}&port=${port}`,
    );
    this.after(tunnel, SLOW, () => {
      if (tunnel.state === "opening") this.set(tunnel, { state: "slow" });
    });
    this.meet(tunnel, meet, secret, 0, Date.now() + APP_WAIT);
    this.tell();
  }

  close(slot: number) {
    const tunnel = this.tunnels.get(slot);
    if (!tunnel) return;
    this.stop(tunnel);
    this.tunnels.delete(slot);
    this.tell();
  }
  closeAll() {
    for (const slot of [...this.tunnels.keys()]) this.close(slot);
  }

  private tell() {
    this.changed(
      [...this.tunnels.values()].map(
        ({ slot, host, port, local, state, problem }) => ({
          slot,
          host,
          port,
          local,
          state,
          problem,
        }),
      ),
    );
  }
  private set(tunnel: Running, change: Partial<Tunnel>) {
    Object.assign(tunnel, change);
    if (this.tunnels.get(tunnel.slot) === tunnel) this.tell();
  }
  private after(tunnel: Running, wait: number, run: () => void) {
    const timer = setTimeout(() => {
      tunnel.timers.delete(timer);
      run();
    }, wait);
    tunnel.timers.add(timer);
  }

  /** Looks for the app at each of the link's ports in turn, until it answers. */
  private meet(
    tunnel: Running,
    ports: number[],
    secret: string,
    turn: number,
    until: number,
  ) {
    const socket = new WebSocket(
      `ws://127.0.0.1:${ports[turn % ports.length]}/${secret}`,
    );
    socket.binaryType = "arraybuffer";
    tunnel.socket = socket;
    let met = false;
    socket.onopen = () => (met = true);
    socket.onmessage = ({ data }) => {
      if (data instanceof ArrayBuffer) {
        this.fromApp(tunnel, data);
        return;
      }
      const said = JSON.parse(String(data)) as { type?: string; port?: number };
      if (said.type === "listening" && said.port)
        this.set(tunnel, { state: "open", local: said.port });
    };
    socket.onclose = () => {
      if (tunnel.socket !== socket) return;
      if (met || Date.now() > until) {
        this.stop(tunnel);
        this.set(tunnel, { state: met ? "closed" : "ended", local: null });
      } else
        this.after(tunnel, 300, () =>
          this.meet(tunnel, ports, secret, turn + 1, until),
        );
    };
  }

  private stop(tunnel: Running) {
    for (const timer of tunnel.timers) clearTimeout(timer);
    tunnel.timers.clear();
    for (const id of tunnel.connections)
      this.toComputer(message(this.outer(tunnel, id), CLOSE, Uint8Array.of(0)));
    tunnel.connections.clear();
    const socket = tunnel.socket;
    tunnel.socket = null;
    socket?.close();
  }

  private outer(tunnel: Running, id: number) {
    return ((tunnel.slot << 24) | id) >>> 0;
  }
  private toComputer(bytes: Uint8Array<ArrayBuffer>) {
    if (this.channel?.readyState !== "open") return false;
    this.channel.send(bytes);
    return true;
  }
  private refuse(tunnel: Running, id: number, reason: number) {
    if (tunnel.socket?.readyState === WebSocket.OPEN)
      tunnel.socket.send(message(id, CLOSE, Uint8Array.of(reason)));
  }

  private fromApp(tunnel: Running, data: ArrayBuffer) {
    if (data.byteLength < 5) return;
    const view = new DataView(data);
    const id = view.getUint32(0) & 0xffffff;
    const kind = view.getUint8(4);
    if (kind === OPEN) {
      const host = new TextEncoder().encode(tunnel.host);
      const target = new Uint8Array(2 + host.length);
      new DataView(target.buffer).setUint16(0, tunnel.port);
      target.set(host, 2);
      if (this.toComputer(message(this.outer(tunnel, id), OPEN, target)))
        tunnel.connections.add(id);
      else this.refuse(tunnel, id, REFUSED);
      return;
    }
    if (!tunnel.connections.has(id)) return;
    if (kind === CLOSE) tunnel.connections.delete(id);
    view.setUint32(0, this.outer(tunnel, id));
    this.toComputer(new Uint8Array(data));
  }

  private fromComputer(data: ArrayBuffer) {
    if (data.byteLength < 5) return;
    const view = new DataView(data);
    const number = view.getUint32(0);
    if (number >>> 24 === PAGE) {
      this.pages
        .get(number & 0xffffff)
        ?.take(view.getUint8(4), new Uint8Array(data, 5));
      return;
    }
    const tunnel = this.tunnels.get(number >>> 24);
    const id = number & 0xffffff;
    if (!tunnel?.connections.has(id)) return;
    if (view.getUint8(4) === CLOSE) {
      tunnel.connections.delete(id);
      const reason = data.byteLength > 5 ? view.getUint8(5) : 0;
      const problem =
        reason === REFUSED
          ? "refused"
          : reason === LOCKED
            ? "locked"
            : reason === TOO_MANY
              ? "too-many"
              : "";
      if (problem) this.set(tunnel, { problem });
    } else if (tunnel.problem) this.set(tunnel, { problem: "" });
    view.setUint32(0, id);
    if (tunnel.socket?.readyState === WebSocket.OPEN) tunnel.socket.send(data);
  }
}
