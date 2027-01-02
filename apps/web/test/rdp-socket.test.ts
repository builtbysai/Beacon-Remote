import assert from "node:assert/strict";
import { test } from "node:test";
import { PortTunnels } from "../src/port-tunnels.js";
import { CTRL_ALT_DEL, scanCode } from "../src/rdp-keys.js";
import {
  RdpSocket,
  certificateOf,
  derLength,
  fingerprint,
  routed,
} from "../src/rdp-socket.js";

const settled = () => new Promise((done) => setImmediate(done));
/** DER, as the computer's answer is written. */
const der = (tag: number, ...content: number[]): number[] => {
  const length =
    content.length < 0x80
      ? [content.length]
      : [0x82, content.length >> 8, content.length & 0xff];
  return [tag, ...length, ...content];
};
const certificate = Array.from({ length: 300 }, (_, index) => index & 0xff);
const answer = der(
  0x30,
  ...der(0xa0, ...der(0x02, 0x0d, 0x3e)),
  ...der(0xa6, ...der(0x04, 3, 0, 0, 19)),
  ...der(0xa7, ...der(0x30, ...der(0x04, ...certificate))),
  ...der(0xa9, ...der(0x0c, ...Buffer.from("192.168.1.20:3389"))),
);
const refusal = der(
  0x30,
  ...der(0xa0, ...der(0x02, 0x0d, 0x3e)),
  ...der(0xa1, ...der(0x30, ...der(0xa0, ...der(0x02, 1)))),
);

function lane() {
  const sent: Uint8Array[] = [];
  const channel = {
    readyState: "open",
    send: (bytes: Uint8Array) => void sent.push(bytes.slice()),
  } as unknown as RTCDataChannel;
  const tunnels = new PortTunnels(() => {});
  tunnels.attach(channel);
  const say = (kind: number, payload: number[] = []) =>
    channel.onmessage?.({
      data: Uint8Array.of(255, 0, 0, 1, kind, ...payload).buffer,
    } as MessageEvent);
  return { sent, tunnels, say };
}

test("the computer's answer is read for the device's certificate, and an error carries none", async () => {
  assert.equal(derLength(Uint8Array.of(0x30)), null);
  assert.equal(derLength(Uint8Array.of(0x30, 0x82, 1)), null);
  assert.equal(derLength(Uint8Array.from(answer)), answer.length);
  assert.equal(derLength(Uint8Array.of(0x03, 0, 0, 19)), -1);
  assert.deepEqual([...certificateOf(Uint8Array.from(answer))!], certificate);
  assert.equal(certificateOf(Uint8Array.from(refusal)), null);
  assert.equal(certificateOf(Uint8Array.from(answer.slice(0, 20))), null);
  assert.match(
    await fingerprint(Uint8Array.from(certificate)),
    /^([0-9a-f]{2} ){15}[0-9a-f]{2}$/,
  );
});

test("nothing passes to the client until the person says it is the right computer", async () => {
  const { sent, tunnels, say } = lane();
  const port = tunnels.page("desk", 3389, true);
  // Opened with OPEN_RDP, so that the computer does the encryption.
  assert.equal(sent[0]![4], 7);
  let asked: ((yes: boolean) => void) | null = null;
  let seen: Uint8Array | null = null;
  const socket = new RdpSocket("wss://x", port, (shown) => {
    seen = shown;
    return new Promise((answer) => (asked = answer));
  });
  const events: string[] = [];
  const got: number[][] = [];
  socket.addEventListener("open", () => events.push("open"));
  socket.addEventListener("message", (event) =>
    got.push([...new Uint8Array((event as MessageEvent).data)]),
  );
  socket.addEventListener("close", () => events.push("close"));
  say(6);
  assert.equal(socket.readyState, 1);
  socket.send(Uint8Array.of(0x30, 1, 2));
  assert.deepEqual([...sent[1]!.slice(5)], [0x30, 1, 2]);
  // The answer may come in pieces, with the first bytes after it.
  say(2, answer.slice(0, 7));
  say(2, [...answer.slice(7), 9, 9]);
  await settled();
  assert.deepEqual([...seen!], certificate);
  assert.equal(got.length, 0);
  asked!(true);
  await settled();
  assert.deepEqual(got, [answer, [9, 9]]);
  say(2, [5]);
  assert.deepEqual(got[2], [5]);
  socket.close();
  await settled();
  assert.deepEqual(events, ["open", "close"]);
});

test("a computer the person does not recognise gets nothing, and the connection ends", async () => {
  const { sent, tunnels, say } = lane();
  const socket = new RdpSocket(
    "wss://x",
    tunnels.page("desk", 3389, true),
    async () => false,
  );
  const got: unknown[] = [];
  socket.addEventListener("message", (event) => got.push(event));
  say(6);
  say(2, answer);
  await settled();
  await settled();
  assert.equal(got.length, 0);
  assert.equal(socket.readyState >= 2, true);
  // CLOSE went to the computer.
  assert.equal(sent.at(-1)![4], 5);
});

test("the client's address opens this socket, and every other address an ordinary one", () => {
  const before = globalThis.WebSocket;
  const made: string[] = [];
  globalThis.WebSocket = function (url: string) {
    made.push(url);
    return { url };
  } as unknown as typeof WebSocket;
  const fake = globalThis.WebSocket;
  try {
    const own = {} as RdpSocket;
    const route = routed(() => own);
    assert.equal(new WebSocket(route.url), own);
    new WebSocket("wss://elsewhere.test/");
    assert.deepEqual(made, ["wss://elsewhere.test/"]);
    route.done();
    assert.equal(globalThis.WebSocket, fake);
  } finally {
    globalThis.WebSocket = before;
  }
});

test("keys go by where they are on a PC keyboard", () => {
  assert.equal(scanCode("KeyA"), 0x1e);
  assert.equal(scanCode("ArrowUp"), 0xe048);
  assert.equal(scanCode("MetaLeft"), 0xe05b);
  assert.equal(scanCode("Unheard"), null);
  assert.deepEqual(CTRL_ALT_DEL, [0x1d, 0x38, 0xe053]);
});

test("the site allows WebAssembly for the client, and still no other code from text", async () => {
  const { readFile } = await import("node:fs/promises");
  const caddy = await readFile(
    new URL("../../../infrastructure/oracle/Caddyfile", import.meta.url),
    "utf8",
  );
  const rule = /Content-Security-Policy "([^"]*)"/.exec(caddy)![1]!;
  const scripts = / script-src ([^;]*);/.exec(rule)![1]!;
  assert.equal(scripts, "'self' 'wasm-unsafe-eval'");
  assert.doesNotMatch(rule, /'unsafe-eval'|'unsafe-inline'/);
});
