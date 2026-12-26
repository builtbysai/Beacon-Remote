import assert from "node:assert/strict";
import {
  generateKeyPairSync,
  type KeyObject,
  randomBytes,
  randomUUID,
  sign,
} from "node:crypto";
import { test } from "node:test";
import {
  base64url,
  delegationBytes,
  signinBindingMessage,
  statementBytes,
} from "@beacon-remote/protocol";
import type { IdentityVerdict } from "../src/peer-trust.js";
import {
  SignInConnection,
  type SignInConnectionPorts,
} from "../src/signin-connection.js";
import { SignInLease } from "../src/signin-lease.js";
import type { SignInInputScope } from "../src/signin-input.js";

const flush = () => new Promise<void>((resolve) => setImmediate(resolve));
type KeyPair = { publicKey: KeyObject; privateKey: KeyObject };
/** The computer's own key, which this browser has not seen before. */
const owner = generateKeyPairSync("ed25519");
const raw = (key: KeyPair) =>
  new Uint8Array(
    key.publicKey.export({ format: "der", type: "spki" }).subarray(-32),
  );
class Socket {
  readyState = 1;
  bufferedAmount = 0;
  closed = 0;
  sent: Record<string, unknown>[] = [];
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  send(body: string) {
    this.sent.push(JSON.parse(body));
  }
  close() {
    this.closed++;
    this.readyState = 3;
    this.onclose?.();
  }
  receive(body: unknown) {
    this.onmessage?.({ data: JSON.stringify(body) });
  }
}
class Peer {
  connectionState = "new";
  closed = 0;
  localCalls = 0;
  answerCalls = 0;
  remoteDescription: unknown = null;
  remoteGate?: Promise<void>;
  onconnectionstatechange: (() => void) | null = null;
  onicecandidate: ((event: unknown) => void) | null = null;
  ontrack: ((event: unknown) => void) | null = null;
  ondatachannel: ((event: { channel: unknown }) => void) | null = null;
  async setRemoteDescription(description: unknown) {
    await this.remoteGate;
    this.remoteDescription = description;
  }
  async createAnswer() {
    this.answerCalls++;
    return { type: "answer", sdp: "synthetic-answer" };
  }
  async setLocalDescription() {
    this.localCalls++;
  }
  async addIceCandidate() {}
  close() {
    this.closed++;
    this.connectionState = "closed";
    this.onconnectionstatechange?.();
  }
  state(state: string) {
    this.connectionState = state;
    this.onconnectionstatechange?.();
  }
}
function fixture(connectable = true) {
  const id = randomUUID(),
    instanceId = randomUUID(),
    socket = new Socket(),
    peer = new Peer();
  const requests: string[] = [],
    ended: string[] = [],
    urls: string[] = [];
  let peers = 0,
    disposed = 0,
    scope: SignInInputScope | undefined;
  let tick = () => {};
  let wall = Date.now(),
    mono = performance.now();
  const machine = randomUUID(),
    judged: string[] = [],
    pins = new Map<string, string>();
  const ready = {
    type: "ready",
    scope: "windows:sign-in",
    leaseId: id,
    instanceId,
    consoleSessionId: 1,
    workerPublicKey: randomBytes(32).toString("base64"),
    iceServers: [{ urls: ["stun:127.0.0.1:3478"] }],
    iceTransportPolicy: "all",
    files: false,
    clipboard: false,
    audio: false,
    recording: false,
    automation: false,
  };
  const ports: SignInConnectionPorts = {
    reserve: (machine, onEnd, signal) =>
      SignInLease.reserve(machine, onEnd, signal, {
        wall: () => wall,
        monotonic: () => mono,
        request: async (path) => {
          requests.push(path);
          return path.endsWith("/signin-leases")
            ? {
                id,
                scope: "windows:sign-in",
                expiresAtMillis: wall + 15_000,
                connectable,
                files: false,
                clipboard: false,
                audio: false,
                recording: false,
                automation: false,
              }
            : path.endsWith("/renew")
              ? { scope: "windows:sign-in", expiresAtMillis: wall + 15_000 }
              : { ok: true };
        },
      }),
    socket: (url) => {
      urls.push(url);
      return socket as unknown as WebSocket;
    },
    peer: () => {
      peers++;
      return peer as unknown as RTCPeerConnection;
    },
    schedule: (run) => {
      tick = run;
      return () => {
        tick = () => {};
      };
    },
    origin: "https://remote.example",
    pins: {
      get: (id) => pins.get(id),
      set: (id, code) => void pins.set(id, code),
    },
  };
  const callbacks = {
    identityKey: base64url(raw(owner)) as string | undefined,
    identity: (verdict: IdentityVerdict) => void judged.push(verdict.state),
    status: () => {},
    stream: () => {},
    input: (_channel: RTCDataChannel, context: SignInInputScope) => {
      scope = context;
      return () => {
        disposed++;
      };
    },
    ended: (reason: string) => ended.push(reason),
  };
  return {
    id,
    machine,
    judged,
    pins,
    ready,
    socket,
    peer,
    ports,
    callbacks,
    requests,
    ended,
    urls,
    get peers() {
      return peers;
    },
    get scope() {
      return scope;
    },
    get disposed() {
      return disposed;
    },
    tick: () => tick(),
    advance(ms: number) {
      wall += ms;
      mono += ms;
    },
  };
}
const FINGERPRINT = Array(32).fill("AB").join(":");
const sdp = (fingerprint = FINGERPRINT) =>
  `v=0\r\na=fingerprint:sha-256 ${fingerprint}\r\n`;
/** What an honest computer sends: its key vouches for the service's, the service's for the worker's, and that signs. */
function honest(f: ReturnType<typeof fixture>, machineKey = owner) {
  const service = generateKeyPairSync("ed25519"),
    worker = generateKeyPairSync("ed25519");
  const text = (key: KeyPair, bytes: Uint8Array) =>
    sign(null, bytes, key.privateKey);
  const bound = {
    publicKey: Buffer.from(raw(service)).toString("base64"),
    timestamp: Date.now() - 86_400_000,
    nonce: randomUUID(),
  };
  const binding = {
    ...bound,
    signature: text(
      machineKey,
      Buffer.from(
        signinBindingMessage({
          version: 1,
          machineId: f.machine,
          ...bound,
          signature: "",
        }),
      ),
    ).toString("base64"),
  };
  const delegation = {
    sessionId: f.id,
    sessionKey: base64url(raw(worker)),
    expiresAtMs: Date.now() + 300_000,
  };
  const statement = {
    nonce: base64url(randomBytes(16)),
    expiresAtMs: Date.now() + 30_000,
  };
  const peer = {
    delegation: {
      ...delegation,
      signature: base64url(text(service, delegationBytes(delegation))),
    },
    statement: {
      ...statement,
      signature: base64url(
        text(
          worker,
          statementBytes({
            sessionId: f.id,
            generation: 0,
            role: "host",
            fingerprint: `sha-256 ${FINGERPRINT}`,
            ...statement,
          }),
        ),
      ),
    },
  };
  return {
    ready: { ...f.ready, binding },
    offer: { type: "offer", sdp: sdp(), peer },
  };
}
async function pair(
  f: ReturnType<typeof fixture>,
  { ready, offer }: { ready: object; offer: object } = honest(f),
) {
  f.socket.receive(ready);
  f.socket.receive({ type: "peer-ready", scope: "windows:sign-in" });
  f.socket.receive(offer);
  // The signatures are checked off the main thread, so wait for the verdict rather than a number of turns.
  for (let n = 0; n < 2000 && !f.judged.length; n++) await flush();
  await flush();
  await flush();
}
function inputChannel(label = "beacon-signin-input-v1") {
  return {
    label,
    ordered: true,
    maxPacketLifeTime: null,
    maxRetransmits: null,
    protocol: "",
    closed: 0,
    close() {
      this.closed++;
    },
  };
}

test("scoped negotiation answers the worker and admits only the connected dedicated input lane", async () => {
  const f = fixture();
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  assert.equal(
    f.urls[0],
    `wss://remote.example/api/signin/leases/${f.id}/signal?role=viewer`,
  );
  assert.equal(connection.canInput(), false);
  await pair(f);
  assert.equal(f.peers, 1);
  assert.deepEqual(f.socket.sent, [
    { type: "answer", sdp: "synthetic-answer" },
  ]);
  f.peer.state("connected");
  const channel = inputChannel();
  f.peer.ondatachannel?.({ channel });
  assert.equal(connection.canInput(), true);
  assert.equal(f.scope?.live(), true);
  f.peer.state("disconnected");
  assert.equal(connection.canInput(), false);
  assert.equal(f.scope?.live(), false);
  assert.equal(f.disposed, 1);
  assert.equal(channel.closed, 1);
  assert.equal(f.peer.closed, 1);
  assert.equal(f.socket.closed, 1);
  f.peer.state("connected");
  assert.equal(connection.canInput(), false);
  await flush();
  assert.equal(
    f.requests.filter((path) => path.endsWith("/stop")).length,
    0,
    "transport loss leaves only a bounded backend-verified handoff opportunity",
  );
  connection.stop();
  await flush();
  assert.equal(f.requests.filter((path) => path.endsWith("/stop")).length, 1);
  assert.deepEqual(f.ended, ["unavailable"]);
});

test("unavailable reservations never open a socket or peer", async () => {
  const f = fixture(false);
  await assert.rejects(
    SignInConnection.start(
      f.machine,
      f.callbacks,
      new AbortController().signal,
      f.ports,
    ),
    /unavailable/,
  );
  assert.equal(f.urls.length, 0);
  assert.equal(f.peers, 0);
  await flush();
  assert.equal(f.requests.filter((path) => path.endsWith("/stop")).length, 1);
});

test("wrong lease, widened capabilities, duplicate readiness and unrelated channels end the connection", async () => {
  for (const invalid of ["lease", "capability", "duplicate", "channel"]) {
    const f = fixture();
    const connection = await SignInConnection.start(
      f.machine,
      f.callbacks,
      new AbortController().signal,
      f.ports,
    );
    if (invalid === "lease")
      f.socket.receive({ ...f.ready, leaseId: randomUUID() });
    else if (invalid === "capability")
      f.socket.receive({ ...f.ready, clipboard: true });
    else {
      await pair(f);
      if (invalid === "duplicate") f.socket.receive(f.ready);
      else {
        const channel = inputChannel("beacon-files-v1");
        f.peer.ondatachannel?.({ channel });
        assert.equal(channel.closed, 1);
      }
    }
    await flush();
    assert.equal(connection.canInput(), false);
    assert.deepEqual(f.ended, ["unavailable"]);
    assert.equal(f.socket.closed, 1);
    connection.stop();
    assert.equal(f.ended.length, 1);
  }
});

test("permission steps need the feature channels first, then pass both ways", async () => {
  // Before the connection carries the feature tools, a permission message ends it.
  const early = fixture();
  const first = await SignInConnection.start(
    early.machine,
    { ...early.callbacks, feature: () => {}, permission: () => {} },
    new AbortController().signal,
    early.ports,
  );
  await pair(early);
  early.peer.ondatachannel?.({ channel: inputChannel() });
  early.socket.receive({
    type: "permission-options",
    generation: 0,
    scopes: ["clipboard"],
  });
  await flush();
  assert.deepEqual(early.ended, ["unavailable"]);
  first.stop();

  const f = fixture();
  const steps: unknown[] = [],
    features: string[] = [];
  const connection = await SignInConnection.start(
    f.machine,
    {
      ...f.callbacks,
      feature: (channel) => features.push(channel.label),
      permission: (message) => steps.push(message),
    },
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  f.peer.state("connected");
  f.peer.ondatachannel?.({ channel: inputChannel() });
  // Sending before the tools arrive is a no-op.
  connection.permission({
    type: "permission-request",
    generation: 0,
    attempt: randomUUID(),
    scope: "clipboard",
  });
  assert.deepEqual(f.socket.sent, [
    { type: "answer", sdp: "synthetic-answer" },
  ]);
  f.peer.ondatachannel?.({ channel: inputChannel("beacon-files-v1") });
  f.peer.ondatachannel?.({ channel: inputChannel("beacon-clipboard-v1") });
  assert.deepEqual(features, ["beacon-files-v1", "beacon-clipboard-v1"]);
  // One hello, on the first tool channel.
  assert.deepEqual(f.socket.sent.slice(1), [
    { type: "permission-hello", generation: 0 },
  ]);
  const options = {
    type: "permission-options",
    generation: 0,
    scopes: ["clipboard"],
  };
  f.socket.receive(options);
  await flush();
  assert.deepEqual(steps, [options]);
  const attempt = randomUUID();
  connection.permission({
    type: "permission-request",
    generation: 0,
    attempt,
    scope: "clipboard",
  });
  assert.deepEqual(f.socket.sent.at(-1), {
    type: "permission-request",
    generation: 0,
    attempt,
    scope: "clipboard",
  });
  // A malformed permission message still ends the connection.
  f.socket.receive({
    type: "permission-options",
    generation: 0,
    scopes: ["root"],
  });
  await flush();
  assert.deepEqual(f.ended, ["unavailable"]);
  connection.stop();
});

test("the picture is shown as it arrives, with no added playout delay", async () => {
  const f = fixture();
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  const receiver: Record<string, unknown> = {};
  f.peer.ontrack?.({ track: { kind: "video" }, receiver });
  assert.equal(receiver.jitterBufferTarget, 0);
  assert.equal(receiver.playoutDelayHint, 0);
  connection.stop();
});

test("Stop cancels a blocked SDP operation and its late success cannot emit an answer", async () => {
  const f = fixture();
  let release!: () => void;
  f.peer.remoteGate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  connection.stop();
  release();
  await flush();
  assert.equal(f.peer.answerCalls, 0);
  assert.equal(f.peer.localCalls, 0);
  assert.equal(f.socket.sent.length, 0);
  assert.equal(f.peer.closed, 1);
  assert.deepEqual(f.ended, ["stopped"]);
});

test("the short lifecycle timer ends expired access independently of incoming signaling", async () => {
  const f = fixture();
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  f.peer.state("connected");
  f.advance(15_000);
  f.tick();
  await flush();
  assert.equal(connection.canInput(), false);
  assert.equal(f.peer.closed, 1);
  assert.deepEqual(f.ended, ["expired"]);
});

test("a stalled SDP handler cannot accumulate an unbounded signaling queue", async () => {
  const f = fixture();
  let release!: () => void;
  f.peer.remoteGate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  for (let n = 0; n < 17; n++)
    f.socket.receive({
      type: "candidate",
      candidate: `candidate:${n}`,
      sdpMid: "0",
      sdpMLineIndex: 0,
    });
  assert.equal(f.socket.closed, 1);
  assert.equal(connection.canInput(), false);
  release();
  await flush();
  assert.equal(f.socket.sent.length, 0);
  assert.deepEqual(f.ended, ["unavailable"]);
});

test("a throwing input disposer or UI observer cannot strand peer or signaling resources", async () => {
  const f = fixture();
  f.callbacks.input = () => () => {
    throw new Error("synthetic disposer failure");
  };
  f.callbacks.stream = () => {
    throw new Error("synthetic observer failure");
  };
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  f.peer.state("connected");
  const channel = inputChannel();
  f.peer.ondatachannel?.({ channel });
  assert.doesNotThrow(() => connection.stop());
  assert.equal(channel.closed, 1);
  assert.equal(f.peer.closed, 1);
  assert.equal(f.socket.closed, 1);
  assert.deepEqual(f.ended, ["stopped"]);
});

test("the viewer's camera never outlives its connection, and is not opened by the computer", async () => {
  const f = fixture();
  const connection = await SignInConnection.start(
    f.machine,
    f.callbacks,
    new AbortController().signal,
    f.ports,
  );
  await pair(f);
  f.peer.state("connected");
  f.peer.ondatachannel?.({ channel: inputChannel() });
  const cameraLane = () => ({
    ...inputChannel("beacon-camera-v1"),
    ordered: false,
    maxRetransmits: 0,
  });
  const cameraStream = () => {
    const track = { stopped: 0, stop: () => void track.stopped++ };
    const stream = { getTracks: () => [track], getVideoTracks: () => [] };
    return { track, stream: stream as unknown as MediaStream };
  };
  // A lane the person did not ask for is closed; the connection goes on.
  const unasked = cameraLane();
  f.peer.ondatachannel?.({ channel: unasked });
  assert.equal(unasked.closed, 1);
  assert.equal(connection.canInput(), true);
  // Turned off by the person: the camera stops, and they are not told what they just did.
  let told = 0;
  const first = cameraStream();
  connection.expectCamera(first.stream, () => told++);
  connection.expectCamera(null);
  assert.deepEqual([first.track.stopped > 0, told], [true, 0]);
  // The connection ends: so does the camera, and the page hears of it once.
  const second = cameraStream();
  connection.expectCamera(second.stream, () => told++);
  connection.stop();
  assert.deepEqual([second.track.stopped > 0, told], [true, 1]);
  // Allowed by the browser only after the end: it goes off again at once.
  const late = cameraStream();
  connection.expectCamera(late.stream, () => told++);
  await flush();
  assert.deepEqual([late.track.stopped > 0, told], [true, 2]);
});

test("a server cannot put another computer, or itself, in place of the one this browser knows", async () => {
  const impostor = generateKeyPairSync("ed25519");
  const start = async (f: ReturnType<typeof fixture>) =>
    SignInConnection.start(
      f.machine,
      f.callbacks,
      new AbortController().signal,
      f.ports,
    );
  // The honest computer is answered, and its key is remembered from its first proof on.
  const known = fixture();
  const connection = await start(known);
  await pair(known);
  assert.deepEqual(known.judged, ["verified"]);
  assert.equal(known.peer.answerCalls, 1);
  const pin = known.pins.get(known.machine)!;
  connection.stop();
  type Sent = ReturnType<typeof honest>;
  const attacks: [string, string, (f: ReturnType<typeof fixture>) => Sent][] = [
    [
      "its own connection under the real proof",
      "failed",
      (f) => {
        const sent = honest(f);
        sent.offer.sdp = sdp(Array(32).fill("CD").join(":"));
        return sent;
      },
    ],
    [
      "a proof made for another connection",
      "failed",
      (f) => ({ ...honest(f), offer: honest(fixture()).offer }),
    ],
    [
      "a service the computer never vouched for",
      "failed",
      (f) => honest(f, impostor),
    ],
    [
      "a new key it lists as the computer's",
      "changed",
      (f) => {
        f.callbacks.identityKey = base64url(raw(impostor));
        return honest(f, impostor);
      },
    ],
    [
      "no proof",
      "unproven",
      (f) => {
        const { ready, offer } = honest(f);
        return { ready, offer: { ...offer, peer: undefined as never } };
      },
    ],
    [
      "no word for the service",
      "unproven",
      (f) => ({ ...honest(f), ready: { ...f.ready } as Sent["ready"] }),
    ],
  ];
  for (const [what, verdict, attack] of attacks) {
    const f = fixture();
    f.pins.set(f.machine, pin);
    await start(f);
    await pair(f, attack(f));
    assert.deepEqual(f.judged, [verdict], what);
    assert.equal(f.peer.remoteDescription, null, what);
    assert.equal(f.socket.sent.length, 0, what);
    assert.deepEqual(f.ended, ["identity"], what);
    assert.equal(f.pins.get(f.machine), pin, what);
  }
  // Unlike an approved connection, a first one is refused without a proof too, whatever the strict setting says.
  const first = fixture();
  await start(first);
  const { ready, offer } = honest(first);
  await pair(first, { ready, offer: { ...offer, peer: undefined } });
  assert.deepEqual([first.judged, first.ended], [["unsigned"], ["identity"]]);
});
