import assert from "node:assert/strict";
import { test } from "node:test";
import {
  canTunnel,
  pageAt as pageOf,
  PortTunnels,
  type Tunnel,
} from "../src/port-tunnels.js";

class Socket {
  static made: Socket[] = [];
  static OPEN = 1;
  readyState = 0;
  sent: Uint8Array[] = [];
  onopen?: () => void;
  onclose?: () => void;
  onmessage?: (event: { data: unknown }) => void;
  constructor(readonly url: string) {
    Socket.made.push(this);
  }
  send(data: ArrayBuffer | Uint8Array) {
    this.sent.push(new Uint8Array(data));
  }
  close() {
    this.readyState = 3;
    this.onclose?.();
  }
  answer(port: number) {
    this.readyState = 1;
    this.onopen?.();
    this.onmessage?.({ data: JSON.stringify({ type: "listening", port }) });
  }
}
const frame = (id: number[], kind: number, ...rest: number[]) =>
  Uint8Array.of(...id, kind, ...rest).buffer;

test("a tunnel meets the app, fills in the target and survives a new channel", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  const before = globalThis.WebSocket;
  globalThis.WebSocket = Socket as unknown as typeof WebSocket;
  t.after(() => (globalThis.WebSocket = before));
  const links: string[] = [];
  let list: Tunnel[] = [];
  const tunnels = new PortTunnels((link) => links.push(link));
  tunnels.changed = (next) => (list = next);
  tunnels.open("bad host", 80);
  assert.equal(links.length, 0);
  tunnels.open("router", 80);
  tunnels.open("localhost", 5432);
  const link =
    /^beaconremote:\/\/tunnel\?meet=(\d+)-(\d+)-(\d+)&secret=([\w-]{43})&port=5432$/.exec(
      links[1]!,
    );
  assert.ok(link);
  // The app was not there yet: the next of the link's ports is tried.
  const first = Socket.made[1]!;
  assert.equal(first.url, `ws://127.0.0.1:${link[1]}/${link[4]}`);
  first.onclose!();
  t.mock.timers.tick(300);
  const app = Socket.made.at(-1)!;
  assert.equal(app.url, `ws://127.0.0.1:${link[2]}/${link[4]}`);
  app.answer(50001);
  assert.deepEqual([list[1]!.state, list[1]!.local], ["open", 50001]);

  const sent: number[][] = [];
  const channel = () =>
    ({
      readyState: "open",
      send: (data: Uint8Array) => sent.push([...data]),
    }) as unknown as RTCDataChannel & {
      onmessage: (event: { data: ArrayBuffer }) => void;
    };
  // Without the computer's side a connection is turned away, not left hanging.
  app.onmessage!({ data: frame([0, 0, 0, 1], 1) });
  assert.deepEqual([...app.sent.pop()!], [0, 0, 0, 1, 5, 1]);

  const one = channel();
  tunnels.attach(one);
  app.onmessage!({ data: frame([0, 0, 0, 2], 1) });
  app.onmessage!({ data: frame([0, 0, 0, 2], 2, 9) });
  assert.deepEqual(sent, [
    [1, 0, 0, 2, 1, 5432 >> 8, 5432 & 255, ...Buffer.from("localhost")],
    [1, 0, 0, 2, 2, 9],
  ]);
  one.onmessage({ data: frame([1, 0, 0, 2], 2, 7) });
  assert.deepEqual([...app.sent.pop()!], [0, 0, 0, 2, 2, 7]);
  // Another tunnel's number, or one that was never opened, goes nowhere.
  one.onmessage({ data: frame([0, 0, 0, 2], 2, 7) });
  one.onmessage({ data: frame([1, 0, 0, 3], 2, 7) });
  assert.equal(app.sent.length, 0);

  // A dropped connection ends what ran through it; the tunnel itself stays.
  tunnels.attach(null);
  assert.deepEqual([...app.sent.pop()!], [0, 0, 0, 2, 5, 0]);
  assert.equal(list[1]!.state, "open");
  const two = channel();
  tunnels.attach(two);
  sent.length = 0;
  app.onmessage!({ data: frame([0, 0, 0, 3], 1) });
  assert.equal(sent.length, 1);
  two.onmessage({ data: frame([1, 0, 0, 3], 5, 1) });
  assert.equal(list[1]!.problem, "refused");

  tunnels.closeAll();
  assert.deepEqual(list, []);
  assert.ok(Socket.made.every((socket) => socket.readyState !== 1));
});

test("a page is offered once the tunnel is open, and not for Remote Desktop", () => {
  const pageAt = (tunnel: Parameters<typeof pageOf>[0]) =>
    pageOf(tunnel, "Windows NT 10.0");
  const onPhone = (tunnel: Parameters<typeof pageOf>[0]) =>
    pageOf(tunnel, "Linux; Android 16");
  assert.equal(
    onPhone({ port: 443, local: 40443 }),
    "beaconremote://tunnel?page=40443&secure=1",
  );
  assert.equal(
    onPhone({ port: 80, local: 40080 }),
    "beaconremote://tunnel?page=40080&secure=0",
  );
  assert.equal(pageAt({ port: 80, local: null }), null);
  assert.equal(pageAt({ port: 80, local: 40080 }), "http://127.0.0.1:40080/");
  assert.equal(pageAt({ port: 443, local: 40443 }), "https://127.0.0.1:40443/");
  assert.equal(pageAt({ port: 3389, local: 40001 }), null);
});

test("tunnels are offered where the app can open the port", () => {
  assert.ok(canTunnel("Mozilla/5.0 (Windows NT 10.0; Win64; x64)"));
  assert.ok(canTunnel("Mozilla/5.0 (Linux; Android 16; Pixel 9)"));
  assert.ok(!canTunnel("Mozilla/5.0 (X11; Linux x86_64)"));
  assert.ok(!canTunnel("Mozilla/5.0 (iPhone; CPU iPhone OS 19_0)"));
});

test("a tunnel that the device closed is not one that never answered", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  const before = globalThis.WebSocket;
  globalThis.WebSocket = Socket as unknown as typeof WebSocket;
  t.after(() => (globalThis.WebSocket = before));
  Socket.made = [];
  const ports = new PortTunnels(() => {});
  let shown: Tunnel[] = [];
  ports.changed = (tunnels) => (shown = tunnels);
  ports.open("localhost", 80);
  Socket.made[0]!.onopen?.();
  Socket.made[0]!.onclose?.();
  assert.equal(shown[0]!.state, "closed");
  ports.closeAll();
});
