import {
  signinViewerSignal,
  type SignInReady,
  type SignInContext,
  type HostProof,
  type PinStore,
  type ViewerProofWire,
} from "@beacon-remote/protocol";
import {
  admission,
  browserPinStore,
  judgeSignInOffer,
  type IdentityVerdict,
} from "./peer-trust.js";
import { answerProof, viewerKey } from "./viewer-key.js";
import { SignInLease, type SignInEndReason } from "./signin-lease.js";
import type { SignInInputScope } from "./signin-input.js";
import { reportEnded, reportError } from "./error-reports.js";
import { logEvent, logPeer, logSocket } from "./event-log.js";
import { SoundPlayer } from "./sound-player.js";
import { FolderShare, type FolderStatus } from "./folder-share.js";
import { CameraSender } from "./camera-sender.js";
import { CheckClient } from "./check-client.js";
import { TerminalClient } from "./terminal-client.js";
import {
  DirectVideo,
  directVideoSupported,
  tapEncodedFrames,
} from "./direct-video.js";

// A slow phone needs seconds for one step of its media engine; ending it early only makes it start over.
/** Messages or addresses of the computer that may wait: one with many network adapters sends all its addresses at once. */
const MAX_WAITING = 64;
const STEP_MS = 10_000;
const CONNECT_MS = 25_000;
/** How long a working connection may be without network. The computer waits as long (`signin_media.rs`). */
const NETWORK_AWAY_MS = 8_000;

type Callbacks = {
  /** The key the server lists for this computer; the offer is checked against it and the remembered one (ADR 0061). */
  identityKey: string | undefined;
  /** Runs before the place is asked for: another device of this person gives it up first (ADR 0120). */
  makeRoom?: () => Promise<void>;
  /** What the check said. Anything but a verified computer also ends the connection with "identity". */
  identity: (verdict: IdentityVerdict) => void;
  status: (message: string) => void;
  stream: (stream: MediaStream | null) => void;
  input: (channel: RTCDataChannel, scope: SignInInputScope) => () => void;
  ended: (reason: SignInEndReason) => void;
  /** A feature channel the console connection carries once on the owner's desktop (ADR 0068 stage 2). */
  feature?: (channel: RTCDataChannel) => void;
  /** A live permission step for those features (options, pending, result, unavailable). */
  permission?: (message: unknown) => void;
  /** Whether the page opens with something in front of the picture, so that the computer need not send much of it. */
  pictureBehind?: () => boolean;
  /** The computer's sound stopped by itself (its player gave up). */
  soundEnded?: () => void;
};
/** The viewer's permission commands on a continuing console connection; a sign-in lease's generation is always 0. */
export type SignInPermissionCommand =
  | {
      type: "permission-request";
      generation: number;
      attempt: string;
      scope: string;
    }
  | { type: "permission-cancel"; generation: number; id: string };
/** The feature channels a continuing console connection may open, in the worker's lane order. */
export const FEATURE_LABELS = new Set([
  "beacon-files-v1",
  "beacon-drive-v1",
  "beacon-print-v1",
  "beacon-clipboard-v1",
  "beacon-ui-tree-v1",
]);
export type SignInConnectionPorts = {
  reserve: typeof SignInLease.reserve;
  socket: (url: string) => WebSocket;
  peer: (config: RTCConfiguration) => RTCPeerConnection;
  schedule: (callback: () => void) => () => void;
  /** Milliseconds that only go forward. */
  now?: () => number;
  origin: string;
  pins: PinStore;
  /** This browser's word for its answer (ADR 0078). */
  prove: (
    leaseId: string,
    offerNonce: string,
    sdp: string,
  ) => Promise<ViewerProofWire>;
};
const defaults = (): SignInConnectionPorts => ({
  reserve: SignInLease.reserve,
  socket: (url) => logSocket(new WebSocket(url)),
  peer: (config) => logPeer(new RTCPeerConnection(config)),
  schedule: (callback) => {
    const timer = setInterval(callback, 100);
    return () => clearInterval(timer);
  },
  origin: window.location.origin,
  pins: browserPinStore(),
  prove: async (...answer) => answerProof(await viewerKey(), ...answer),
});
function iceConfiguration(ready: SignInReady): RTCConfiguration {
  let relay = false;
  for (const server of ready.iceServers) {
    const stun = server.urls.every((url) => url.startsWith("stun:"));
    const turn = server.urls.every(
      (url) => url.startsWith("turn:") || url.startsWith("turns:"),
    );
    if (stun) {
      if (server.username !== undefined || server.credential !== undefined)
        throw new Error();
    } else if (turn) {
      const split = server.username?.split(":");
      const expires = Number(split?.[0]);
      if (
        !server.credential ||
        split?.slice(1).join(":") !== `beacon-remote:${ready.leaseId}:viewer` ||
        !Number.isSafeInteger(expires) ||
        expires * 1000 <= Date.now() ||
        expires * 1000 > Date.now() + 331_000
      )
        throw new Error();
      relay = true;
    } else throw new Error();
  }
  if (ready.iceTransportPolicy === "relay" && !relay) throw new Error();
  return {
    iceServers: ready.iceServers,
    iceTransportPolicy: ready.iceTransportPolicy,
    bundlePolicy: "max-bundle",
  };
}
export class SignInConnection {
  private ended = false;
  /** What first ended this connection, in a word: shown when it cannot come back, so a report says where to look. */
  cause = "";
  private readonly abort = new AbortController();
  private socket?: WebSocket;
  private peer?: RTCPeerConnection;
  private ready?: SignInReady;
  private paired = false;
  private offered = false;
  private answered = false;
  private candidates: RTCIceCandidateInit[] = [];
  private channel?: RTCDataChannel;
  private readonly features = new Map<string, RTCDataChannel>();
  private disposeInput?: () => void;
  private track?: MediaStreamTrack;
  /** ADR 0071: this page decodes the received frames itself (no jitter buffer) while this is set. */
  private readonly encoded = directVideoSupported();
  private direct: DirectVideo | null = null;
  private directStream: MediaStream | null = null;
  /** What the page shows now: this page's own stream, or the ordinary track. */
  private published: MediaStream | MediaStreamTrack | null = null;
  private copies?: RTCDataChannel;
  /** Roadmap M5: the page asked for the computer's sound, with the AudioContext made on that click, and its player. */
  private soundContext: AudioContext | null = null;
  private sound: SoundPlayer | null = null;
  /** Roadmap M4: the folder this page shares as a drive, what to tell the page about it, and its server. */
  private folderRoot: FileSystemDirectoryHandle | null = null;
  private folderStatus: ((status: FolderStatus) => void) | null = null;
  private folder: FolderShare | null = null;
  /** ADR 0080: the page asked for a terminal and takes its channel, once. */
  private terminal: ((client: TerminalClient) => void) | null = null;
  /** ADR 0118: the same for a check. */
  private check: ((client: CheckClient) => void) | null = null;
  private tunnelLane: ((channel: RTCDataChannel) => void) | null = null;
  /** Roadmap M6: this device's camera, turned on by the person on a click, and what sends it once the lane opens. */
  private camera: {
    stream: MediaStream;
    ended: () => void;
    waiting: ReturnType<typeof setTimeout>;
    sender?: CameraSender;
  } | null = null;
  /** The person allowed the computer to change files there (and the browser granted read-write). */
  private folderWrite = false;
  private serial = Promise.resolve();
  private pending = 0;
  private bytes = 0;
  private frames = 0;
  private frameStart = performance.now();
  private readonly started = performance.now();
  private cancelTimer?: () => void;
  /** Since when the network has been away, on a connection that worked. */
  private awaySince: number | null = null;
  private constructor(
    private readonly machine: string,
    private readonly lease: SignInLease,
    private readonly callbacks: Callbacks,
    private readonly ports: SignInConnectionPorts,
  ) {}
  static async start(
    machine: string,
    callbacks: Callbacks,
    signal: AbortSignal,
    ports = defaults(),
  ): Promise<SignInConnection> {
    const current: { connection?: SignInConnection } = {};
    await callbacks.makeRoom?.();
    const lease = await ports.reserve(
      machine,
      (reason) => current.connection?.end(reason, "lease"),
      signal,
    );
    const connection = new SignInConnection(machine, lease, callbacks, ports);
    current.connection = connection;
    if (signal.aborted || !lease.live() || !lease.grant.connectable) {
      connection.end("unavailable");
      lease.stop();
      throw new Error("Windows sign-in is unavailable");
    }
    try {
      connection.open();
      return connection;
    } catch {
      connection.end("unavailable");
      lease.stop();
      throw new Error("Could not open Windows sign-in");
    }
  }
  get leaseId() {
    return this.lease.grant.id;
  }
  private live() {
    return !this.ended && this.lease.live();
  }
  /** The network is away for a moment: nothing gets through, and nothing is kept to be done later. */
  private away() {
    return this.live() && this.awaySince !== null;
  }
  private now() {
    return this.ports.now ? this.ports.now() : performance.now();
  }
  /** For the connection's own numbers only. */
  measured() {
    return this.live() ? (this.peer ?? null) : null;
  }
  canInput() {
    return (
      this.live() &&
      this.peer?.connectionState === "connected" &&
      this.answered &&
      this.socket?.readyState === 1
    );
  }
  private open() {
    const url = new URL(
      `/api/signin/leases/${this.lease.grant.id}/signal`,
      this.ports.origin,
    );
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    url.searchParams.set("role", "viewer");
    const socket = this.ports.socket(url.href);
    this.socket = socket;
    socket.onmessage = (event) => {
      if (!this.live()) return;
      const size =
        typeof event.data === "string"
          ? new TextEncoder().encode(event.data).length
          : Infinity;
      if (
        size > 65536 ||
        this.pending >= MAX_WAITING ||
        this.bytes + size > 131072
      ) {
        this.end("unavailable", "server-size");
        return;
      }
      if (performance.now() - this.frameStart >= 60_000) {
        this.frameStart = performance.now();
        this.frames = 0;
      }
      if (++this.frames > 256) {
        this.end("unavailable", "server-rate");
        return;
      }
      this.pending++;
      this.bytes += size;
      this.serial = this.serial
        .then(() => this.message(event.data))
        .catch((error) => {
          // An error without words is this page's own way out, counted by the name below.
          if (this.live() && error instanceof Error && error.message)
            reportError(error);
          this.end("unavailable", "server-message");
        })
        .finally(() => {
          this.pending--;
          this.bytes -= size;
        });
    };
    socket.onclose = () => this.end("unavailable", "server-closed");
    socket.onerror = () => this.end("unavailable", "server-error");
    this.cancelTimer = this.ports.schedule(() => {
      if (!this.live()) return;
      void this.lease.maintain().catch(() => this.end("unavailable", "lease"));
      if (this.awaySince !== null) {
        if (this.now() - this.awaySince >= NETWORK_AWAY_MS)
          this.end("unavailable", "peer-disconnected");
        return;
      }
      if (
        this.peer?.connectionState !== "connected" &&
        performance.now() - this.started >= CONNECT_MS
      )
        this.end("unavailable", "no-route");
    });
    this.callbacks.status("Connecting…");
  }
  private send(message: unknown) {
    if (
      !this.live() ||
      this.socket?.readyState !== 1 ||
      this.socket.bufferedAmount > 131072
    )
      throw new Error();
    const body = JSON.stringify(message);
    if (new TextEncoder().encode(body).length > 65536) throw new Error();
    this.socket.send(body);
  }
  private async checked<T>(operation: Promise<T>): Promise<T> {
    if (!this.live()) throw new Error();
    const signal = AbortSignal.any([
      this.abort.signal,
      AbortSignal.timeout(STEP_MS),
    ]);
    signal.throwIfAborted();
    let rejectAbort: () => void = () => {};
    try {
      const stopped = new Promise<never>((_resolve, reject) => {
        rejectAbort = () => reject(new Error());
        signal.addEventListener("abort", rejectAbort, { once: true });
      });
      const value = await Promise.race([operation, stopped]);
      if (signal.aborted || !this.live()) throw new Error();
      return value;
    } finally {
      signal.removeEventListener("abort", rejectAbort);
    }
  }
  private async message(raw: string) {
    if (!this.live()) return;
    const parsed = signinViewerSignal.safeParse(JSON.parse(raw));
    if (!parsed.success) throw new Error();
    const message = parsed.data;
    if (message.type.startsWith("permission-")) {
      // Only once the connection carries the feature tools, and only for a view that asked.
      if (!this.features.size || !this.callbacks.permission) throw new Error();
      this.callbacks.permission(message);
      return;
    }
    if (message.type === "ready") {
      if (this.ready || message.leaseId !== this.lease.grant.id)
        throw new Error();
      this.ready = message;
      // Encoded frames are only offered when asked for at creation (Chrome's encoded streams).
      this.peer = this.ports.peer({
        ...iceConfiguration(message),
        ...(this.encoded ? { encodedInsertableStreams: true } : {}),
      } as RTCConfiguration);
      const peer = this.peer;
      peer.onconnectionstatechange = () => {
        if (!this.live()) return;
        if (peer.connectionState === "disconnected") {
          // From Wi-Fi to the garden and back: often it returns by itself. The computer waits as long, lets go of
          // what was held, and the permission still ends by its own time.
          this.awaySince ??= this.now();
          this.callbacks.status("Waiting for the network…");
          return;
        }
        if (["failed", "closed"].includes(peer.connectionState)) {
          this.end("unavailable", `peer-${peer.connectionState}`);
          return;
        }
        if (peer.connectionState === "connected") {
          if (this.awaySince !== null) {
            this.awaySince = null;
            this.callbacks.status("Connected again.");
            // What shows the picture may have changed meanwhile (the frames that waited arrive all at once).
            this.publish();
            return;
          }
          this.publish();
          this.callbacks.status("Connecting…");
        }
      };
      peer.onicecandidate = (event) => {
        if (!event.candidate || !this.live()) return;
        try {
          const candidate = event.candidate.toJSON();
          this.send({
            type: "candidate",
            candidate: candidate.candidate,
            sdpMid: candidate.sdpMid ?? null,
            sdpMLineIndex: candidate.sdpMLineIndex ?? null,
          });
        } catch {
          this.end("unavailable", "candidate");
        }
      };
      peer.ontrack = (event) => {
        if (!this.live()) return;
        if (event.track.kind !== "video" || this.track) {
          this.end("unavailable", "track");
          return;
        }
        this.track = event.track;
        // Show each picture the moment it arrives, as the desktop viewer does: this connection now carries the whole
        // session (ADR 0068), and the browser's default playout delay added well over 100 ms on the lab laptop.
        const receiver = event.receiver as RTCRtpReceiver & {
          jitterBufferTarget?: number | null;
          playoutDelayHint?: number | null;
        };
        try {
          receiver.jitterBufferTarget = 0;
          receiver.playoutDelayHint = 0;
        } catch {
          // Older browsers ignore the hint.
        }
        event.track.onended = () => this.end("unavailable", "track-ended");
        // ADR 0071: decode the frames here as they arrive and show them through a generated track; the ordinary track
        // stays ready underneath and takes over if anything here fails.
        if (this.encoded) {
          this.direct = new DirectVideo({
            stream: (stream) => {
              this.directStream = stream;
              if (this.live()) this.publish();
            },
            failed: () => {
              this.direct = null;
              this.directStream = null;
              if (this.live()) this.publish();
            },
          });
          if (!tapEncodedFrames(event.receiver, () => this.direct)) {
            this.direct.close();
            this.direct = null;
          }
        }
        this.publish();
      };
      peer.ondatachannel = (event) => {
        const channel = event.channel;
        // Roadmap M4: the folder channel, only after this page shared a folder (ordered and reliable).
        if (
          channel.label === "beacon-folder-v1" &&
          this.live() &&
          this.folderRoot &&
          !this.folder &&
          channel.ordered &&
          channel.maxPacketLifeTime === null &&
          channel.maxRetransmits === null &&
          channel.protocol === ""
        ) {
          channel.binaryType = "arraybuffer";
          const share = new FolderShare(
            this.folderRoot,
            {
              sendText: (text) => {
                if (channel.readyState === "open") channel.send(text);
              },
              sendBinary: (data) => {
                if (channel.readyState === "open") channel.send(data);
              },
            },
            this.folderWrite,
          );
          if (this.folderStatus) share.onStatus = this.folderStatus;
          channel.onmessage = (message) => {
            if (typeof message.data === "string") share.receive(message.data);
            else if (message.data instanceof ArrayBuffer)
              share.receiveBinary(message.data);
          };
          // The share message goes first: the computer shows the drive only after it.
          if (channel.readyState === "open") share.start();
          else channel.onopen = () => share.start();
          channel.onclose = () => {
            share.close();
            // Not the person's doing (that clears `folder` first): say so, and let them share again.
            if (this.folder !== share) return;
            this.folder = null;
            this.folderRoot = null;
            if (this.live()) share.onStatus("ended");
          };
          this.folder = share;
          return;
        }
        // Roadmap M6: the camera channel, only while this page has its camera on (unordered, no retransmits).
        if (
          channel.label === "beacon-camera-v1" &&
          this.live() &&
          !channel.ordered &&
          channel.maxRetransmits === 0 &&
          channel.protocol === ""
        ) {
          const camera = this.camera;
          // Turned off again before the lane came: it is not needed, and nothing is wrong.
          if (!camera || camera.sender) {
            channel.close();
            return;
          }
          clearTimeout(camera.waiting);
          camera.sender = new CameraSender(channel, camera.stream, () => {
            if (this.camera === camera) this.cameraLost();
          });
          return;
        }
        // ADR 0080: the terminal, only after this page asked for it (ordered, everything arrives).
        if (
          channel.label === "beacon-terminal-v1" &&
          this.live() &&
          channel.ordered &&
          channel.maxPacketLifeTime === null &&
          channel.maxRetransmits === null &&
          channel.protocol === ""
        ) {
          const take = this.terminal;
          this.terminal = null;
          // Closed again before the channel came: it is not needed, and nothing is wrong.
          if (take) take(new TerminalClient(channel));
          else channel.close();
          return;
        }
        // ADR 0118: a check, in the same way.
        if (
          channel.label === "beacon-check-v1" &&
          this.live() &&
          channel.ordered &&
          channel.maxPacketLifeTime === null &&
          channel.maxRetransmits === null &&
          channel.protocol === ""
        ) {
          const take = this.check;
          this.check = null;
          if (take) take(new CheckClient(channel));
          else channel.close();
          return;
        }
        // ADR 0082: the tunnels to ports, in the same way.
        if (
          channel.label === "beacon-ports-v1" &&
          this.live() &&
          channel.ordered &&
          channel.maxPacketLifeTime === null &&
          channel.maxRetransmits === null &&
          channel.protocol === ""
        ) {
          const take = this.tunnelLane;
          this.tunnelLane = null;
          if (take) take(channel);
          else channel.close();
          return;
        }
        // ADR 0071: copies of small frames, only for this page's own decoder (unordered, no retransmits).
        if (
          channel.label === "beacon-frames-v1" &&
          this.live() &&
          this.encoded &&
          !this.copies &&
          !channel.ordered &&
          channel.maxRetransmits === 0 &&
          channel.protocol === ""
        ) {
          this.copies = channel;
          channel.binaryType = "arraybuffer";
          channel.onmessage = (message) => {
            if (this.live() && message.data instanceof ArrayBuffer)
              this.direct?.feedCopy(message.data);
          };
          return;
        }
        // Roadmap M5: the sound channel, only after this page asked for it (unordered, no retransmits).
        if (
          channel.label === "beacon-sound-v1" &&
          this.live() &&
          this.soundContext &&
          !this.sound &&
          !channel.ordered &&
          channel.maxRetransmits === 0 &&
          channel.protocol === ""
        ) {
          const player = new SoundPlayer(channel, this.soundContext, () => {
            if (this.sound !== player) return;
            this.sound = null;
            this.callbacks.soundEnded?.();
          });
          this.sound = player;
          return;
        }
        // ADR 0068 stage 2: once the console connection is on the owner's desktop, the worker opens the feature
        // channels (one of each label, ordered and reliable) after its input channel. Anything else still ends it.
        // A label comes again when the app there was closed and opened: the new channel takes the old one's place.
        if (
          FEATURE_LABELS.has(channel.label) &&
          this.live() &&
          this.channel &&
          this.callbacks.feature &&
          channel.ordered &&
          channel.maxPacketLifeTime === null &&
          channel.maxRetransmits === null &&
          channel.protocol === ""
        ) {
          const first = this.features.size === 0;
          const old = this.features.get(channel.label);
          if (old && old.readyState !== "closed") {
            // Its end is still on the way: said now, and not a second time when it arrives.
            old.dispatchEvent(new Event("close"));
            old.onclose = null;
          }
          this.features.set(channel.label, channel);
          this.callbacks.feature(channel);
          // The feature channels prove the server runs this lease as one continuous connection, so it now accepts
          // permission requests; ask for the tools on offer.
          if (first && this.callbacks.permission)
            try {
              this.send({ type: "permission-hello", generation: 0 });
            } catch {
              this.end("unavailable", "permission");
            }
          return;
        }
        if (
          !this.live() ||
          this.channel ||
          channel.label !== "beacon-signin-input-v1" ||
          !channel.ordered ||
          channel.maxPacketLifeTime !== null ||
          channel.maxRetransmits !== null ||
          channel.protocol !== ""
        ) {
          channel.close();
          this.end("unavailable", "channel");
          return;
        }
        this.channel = channel;
        const binding: SignInContext = {
          leaseId: message.leaseId,
          instanceId: message.instanceId,
          consoleSessionId: message.consoleSessionId,
        };
        try {
          this.disposeInput = this.callbacks.input(channel, {
            ...binding,
            live: () => this.canInput() || this.away(),
            away: () => this.away(),
          });
        } catch {
          this.end("unavailable", "input-start");
        }
      };
    } else if (message.type === "peer-ready") {
      if (!this.ready || this.paired) throw new Error();
      this.paired = true;
    } else if (message.type === "offer") {
      if (!this.peer || !this.paired || this.offered) throw new Error();
      this.offered = true;
      const peer = this.peer;
      // Who made the offer is checked before anything is answered: only the computer this browser knows gets further.
      if (!(await this.proven(message.sdp, message.peer))) return;
      await this.checked(
        peer.setRemoteDescription({ type: "offer", sdp: message.sdp }),
      );
      for (const candidate of this.candidates.splice(0))
        await this.checked(peer.addIceCandidate(candidate));
      const answer = await this.checked(peer.createAnswer());
      await this.checked(peer.setLocalDescription(answer));
      if (!answer.sdp || answer.sdp.length > 32768) throw new Error();
      // Signed for exactly this offer: the computer accepts the answer only from a browser it approved.
      const proof = await this.checked(
        this.ports.prove(
          this.lease.grant.id,
          message.peer!.statement.nonce,
          answer.sdp,
        ),
      );
      this.send({
        type: "answer",
        sdp: answer.sdp,
        peer: proof,
        ...(this.callbacks.pictureBehind?.() ? { picture: false } : {}),
      });
      this.answered = true;
      this.publish();
    } else if (message.type === "candidate") {
      if (!this.peer || !this.paired) throw new Error();
      if (!message.candidate) return;
      const candidate = {
        candidate: message.candidate,
        sdpMid: message.sdpMid ?? null,
        sdpMLineIndex: message.sdpMLineIndex ?? null,
      };
      if (this.peer.remoteDescription)
        await this.checked(this.peer.addIceCandidate(candidate));
      else {
        if (this.candidates.length >= MAX_WAITING) throw new Error();
        this.candidates.push(candidate);
      }
    }
  }
  private async proven(sdp: string, proof: HostProof | undefined) {
    const verdict = await this.checked(
      judgeSignInOffer({
        store: this.ports.pins,
        machineId: this.machine,
        identityKey: this.callbacks.identityKey,
        leaseId: this.lease.grant.id,
        sdp,
        binding: this.ready?.binding,
        proof,
        nowMs: Date.now(),
      }),
    );
    this.callbacks.identity(verdict);
    if (admission(verdict, true) === "admit") return true;
    this.end("identity");
    return false;
  }
  private publish() {
    if (!this.canInput() || !this.track) return;
    const shown = (this.direct && this.directStream) || this.track;
    if (shown === this.published) return;
    this.published = shown;
    this.callbacks.stream(
      shown === this.track
        ? new MediaStream([this.track])
        : (shown as MediaStream),
    );
  }
  /** The person shared a folder (picked on that click) or stopped sharing it. */
  expectFolder(
    root: FileSystemDirectoryHandle | null,
    status: ((status: FolderStatus) => void) | null,
    write = false,
  ) {
    this.folderRoot = root;
    this.folderStatus = status;
    this.folderWrite = root !== null && write;
    if (!root) {
      this.folder?.close();
      this.folder = null;
    }
  }
  /** The person turned the computer's sound on (with the AudioContext made on that click) or off. */
  expectSound(context: AudioContext | null) {
    const before = this.soundContext;
    this.soundContext = context;
    if (before && before !== context)
      void before.close().catch(() => undefined);
    if (!context) {
      this.sound?.close();
      this.sound = null;
    }
  }
  /** The person opened a terminal, or closed it (null). */
  expectTerminal(take: ((client: TerminalClient) => void) | null) {
    this.terminal = take;
  }
  /** The person opened a tunnel, or closed the last one (null). */
  expectCheck(take: ((client: CheckClient) => void) | null) {
    this.check = take;
  }
  expectPorts(take: ((channel: RTCDataChannel) => void) | null) {
    this.tunnelLane = take;
  }
  /** The person turned this device's camera on, or off (null). `ended` says it went off without them. */
  expectCamera(stream: MediaStream | null, ended: () => void = () => {}) {
    const camera = this.camera;
    this.camera = null;
    if (camera) {
      clearTimeout(camera.waiting);
      camera.sender?.close();
      for (const track of camera.stream.getTracks()) track.stop();
    }
    if (!stream) return;
    if (this.ended) {
      for (const track of stream.getTracks()) track.stop();
      queueMicrotask(ended);
      return;
    }
    // A computer that never opens the lane must not leave the camera on.
    this.camera = {
      stream,
      ended,
      waiting: setTimeout(() => this.cameraLost(), 10_000),
    };
  }
  private cameraLost() {
    const ended = this.camera?.ended;
    this.expectCamera(null);
    ended?.();
  }
  /** Sends a permission request or cancel; only once the connection carries the feature tools. */
  permission(command: SignInPermissionCommand) {
    if (!this.features.size || !this.callbacks.permission) return;
    try {
      this.send(command);
    } catch {
      this.end("unavailable", "permission");
    }
  }
  stop() {
    this.lease.stop();
    this.end("stopped");
  }
  handoffContext(): SignInContext | null {
    return this.ready
      ? {
          leaseId: this.ready.leaseId,
          instanceId: this.ready.instanceId,
          consoleSessionId: this.ready.consoleSessionId,
        }
      : null;
  }
  transfer() {
    this.lease.transfer();
  }
  fail(cause = "") {
    this.end("unavailable", cause);
  }
  private end(reason: SignInEndReason, cause = "") {
    if (this.ended) return;
    this.ended = true;
    this.cause = cause;
    logEvent("connection ended", cause || reason);
    if (reason !== "stopped") reportEnded(cause || reason);
    this.abort.abort();
    this.cancelTimer?.();
    if (reason === "unavailable") this.lease.suspend();
    else this.lease.stop();
    this.candidates = [];
    // One failed observer/disposer must not keep another transport alive.
    for (const cleanup of [
      () => this.disposeInput?.(),
      () => this.channel?.close(),
      () => this.direct?.close(),
      () => this.copies?.close(),
      () => this.sound?.close(),
      () => this.folder?.close(),
      () => this.cameraLost(),
      () => void this.soundContext?.close(),
      () => this.track?.stop(),
      () => this.peer?.close(),
      () => this.socket?.close(),
      () => this.callbacks.stream(null),
      () => this.callbacks.ended(reason),
    ]) {
      try {
        cleanup();
      } catch {
        /* Authority is already ended; continue resource teardown. */
      }
    }
  }
}
