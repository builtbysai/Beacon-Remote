// The direct video path (ADR 0071 step 5). The picture still arrives as ordinary RTP video, with its retransmission and
// congestion control, but this page takes each complete encoded frame from the receiver (Chrome's encoded streams)
// and decodes it itself with WebCodecs, showing it through a generated track on the same video element. Chrome hands
// over a frame before its jitter buffer, which held frames 55–280 ms on the lab path although the page asks for zero.
// The frames are also passed on unchanged, so the browser's own decoder keeps the ordinary track ready as the fallback
// and keeps asking for keyframes after a loss.

/** Counters for the lab's latency run (numbers only, never picture data). */
export const directVideoStats = {
  frames: 0,
  decoded: 0,
  shown: 0,
  /** Not decoded: waiting for a keyframe, or already decoded from its copy. */
  skipped: 0,
  dropped: 0,
  /** Copies of small frames received on their own channel, and how many of them came before the video did. */
  copies: 0,
  copiesFirst: 0,
  tapped: false,
  failure: "",
};
(globalThis as { __beaconDirectVideo?: unknown }).__beaconDirectVideo =
  directVideoStats;
/** When each recent frame was received and decoded (by the timestamp it is shown with), for the lab's latency run; times only. */
const frameTimes = new Map<number, { received: number; decoded?: number }>();
(globalThis as { __beaconDirectTimes?: unknown }).__beaconDirectTimes =
  frameTimes;
const noteTime = (timestamp: number, field: "received" | "decoded") => {
  if (field === "received") {
    frameTimes.set(timestamp, { received: performance.now() });
    if (frameTimes.size > 240) {
      const oldest = frameTimes.keys().next().value;
      if (oldest !== undefined) frameTimes.delete(oldest);
    }
  } else {
    const entry = frameTimes.get(timestamp);
    if (entry) entry.decoded = performance.now();
  }
};

type Generator = MediaStreamTrack & {
  writable: WritableStream<VideoFrame>;
};
type GeneratorConstructor = new (init: { kind: "video" }) => Generator;

function generatorConstructor(): GeneratorConstructor | null {
  const candidate = (globalThis as { MediaStreamTrackGenerator?: unknown })
    .MediaStreamTrackGenerator;
  return typeof candidate === "function"
    ? (candidate as GeneratorConstructor)
    : null;
}

/**
 * Encoded frames, WebCodecs and a generated track are all needed (Chrome and Edge today); other browsers keep the
 * ordinary video track. Checked before the peer connection is made, because the encoded streams are asked for there.
 */
export function directVideoSupported(): boolean {
  // An escape hatch while it is new: localStorage "beacon-direct-video" = "off" keeps the ordinary track.
  try {
    if (globalThis.localStorage?.getItem("beacon-direct-video") === "off")
      return false;
  } catch {
    // Storage unavailable: use the default.
  }
  return (
    typeof globalThis.VideoDecoder === "function" &&
    typeof globalThis.EncodedVideoChunk === "function" &&
    typeof globalThis.RTCRtpReceiver === "function" &&
    "createEncodedStreams" in RTCRtpReceiver.prototype &&
    generatorConstructor() !== null
  );
}

/** Names the frame counter among a frame's H.264 user data; the computer (`signin_fast.rs`) writes the same. */
const MARK = new TextEncoder().encode("beacon-frame-v1!");
/**
 * The computer's own number for a frame, or null when it has none. It stands in front of the picture, so only the
 * start of the frame is searched.
 */
export function frameCount(data: ArrayBuffer): number | null {
  const bytes = new Uint8Array(data, 0, Math.min(data.byteLength, 1024));
  for (let at = 0; at + 26 < bytes.length; at++) {
    if (
      bytes[at] !== 0 ||
      bytes[at + 1] !== 0 ||
      bytes[at + 2] !== 1 ||
      bytes[at + 3] !== 6 ||
      bytes[at + 4] !== 5 ||
      bytes[at + 5] !== 21 ||
      !MARK.every((byte, index) => bytes[at + 6 + index] === byte)
    )
      continue;
    // Seven bits a byte, the top bit always set.
    let count = 0;
    for (const byte of bytes.subarray(at + 22, at + 27)) {
      if (byte < 0x80) return null;
      count = count * 128 + (byte & 0x7f);
    }
    return count;
  }
  return null;
}

/** Copies kept while the video frame before them is still on its way. */
const HELD_MAX = 8;
/**
 * Which frames to decode now, and in what order: from a keyframe on, each one following the last. After a gap (a frame
 * the network lost for good) nothing is decoded until the next keyframe, which the browser's own decoder asks the
 * computer for. A frame may come twice, as video and as a copy on its own channel (ADR 0071): the first one counts, and
 * a copy that came before its predecessor waits for it.
 */
export class FrameOrder<T> {
  private waiting = true;
  private last: number | null = null;
  private count: number | null = null;
  private readonly held = new Map<number, T>();

  /** A video frame, with the browser's number for it and the computer's (null before copies were asked for). */
  video(
    key: boolean,
    frameId: number | undefined,
    count: number | null,
    frame: T,
  ): T[] {
    const last = this.last;
    if (!key && frameId !== undefined && last !== null && frameId <= last)
      return []; // repeated or out of order: already past it
    this.last = frameId ?? (key ? null : last);
    if (key) {
      this.waiting = false;
      return this.take(count, frame);
    }
    if (this.waiting) return [];
    if (count !== null && this.count !== null) {
      if (count <= this.count) return []; // its copy came first
      if (count === this.count + 1) return this.take(count, frame);
    } else if (frameId === undefined || last === null || frameId === last + 1)
      return this.take(count, frame);
    this.waiting = true;
    return [];
  }

  /** A copy of a small frame from its own channel. */
  copy(count: number, frame: T): T[] {
    if (!this.waiting && this.count !== null) {
      if (count <= this.count) return [];
      if (count === this.count + 1) return this.take(count, frame);
    }
    this.held.set(count, frame);
    if (this.held.size > HELD_MAX)
      this.held.delete(Math.min(...this.held.keys()));
    return [];
  }

  private take(count: number | null, frame: T): T[] {
    const ready = [frame];
    this.count = count;
    if (count === null) return ready;
    for (let next = count + 1; this.held.has(next); next++) {
      ready.push(this.held.get(next)!);
      this.count = next;
    }
    for (const old of [...this.held.keys()])
      if (old <= this.count!) this.held.delete(old);
    return ready;
  }
}

/** Baseline H.264 up to level 5.1 (4K), in Annex B form as the computer's encoder writes it. */
const CODEC = "avc1.42E033";

/** Frames waiting for the decoder before it is given up: half a second at 60 a second. */
const BEHIND_MAX = 30;

/** What an encoded frame from the receiver looks like here (Chrome's RTCEncodedVideoFrame). */
export type EncodedFrame = {
  type: "key" | "delta" | "empty";
  timestamp: number;
  data: ArrayBuffer;
  getMetadata?: () => { frameId?: number };
};

export type DirectVideoEvents = {
  /** The first decoded picture: show this stream instead of the ordinary track. */
  stream: (stream: MediaStream) => void;
  /** Something here failed: go back to the ordinary track. */
  failed: () => void;
};

type Encoded = { key: boolean; data: ArrayBuffer };

/** Decodes and shows the encoded frames it is fed. `close()` ends it; a failure calls `failed` once. */
export class DirectVideo {
  private decoder: VideoDecoder | null = null;
  private generator: Generator | null = null;
  private writer: WritableStreamDefaultWriter<VideoFrame> | null = null;
  private readonly order = new FrameOrder<Encoded>();
  private timestamp = 0;
  private shown = false;
  private closed = false;

  constructor(private readonly events: DirectVideoEvents) {
    const Generator = generatorConstructor();
    if (!Generator) {
      queueMicrotask(() => this.fail("no track generator"));
      return;
    }
    try {
      this.generator = new Generator({ kind: "video" });
      this.writer = this.generator.writable.getWriter();
      this.decoder = new VideoDecoder({
        output: (frame) => this.show(frame),
        error: (error) => this.fail("decoder: " + error.message),
      });
      this.decoder.configure({ codec: CODEC, optimizeForLatency: true });
    } catch (error) {
      queueMicrotask(() => this.fail("start: " + String(error)));
    }
  }

  /** One frame from the receiver; the caller passes it on to the browser afterwards. Never throws. */
  feed(frame: EncodedFrame) {
    if (this.closed || frame.type === "empty") return;
    directVideoStats.frames += 1;
    const key = frame.type === "key";
    let frameId: number | undefined;
    try {
      frameId = frame.getMetadata?.().frameId;
    } catch {
      frameId = undefined;
    }
    const data = frame.data;
    const ready = this.order.video(key, frameId, frameCount(data), {
      key,
      data,
    });
    if (!ready.length) directVideoStats.skipped += 1;
    for (const next of ready) this.decode(next);
  }

  /** A copy of a small frame from its own channel (ADR 0071). Never throws. */
  feedCopy(data: ArrayBuffer) {
    if (this.closed) return;
    const count = frameCount(data);
    if (count === null) return;
    directVideoStats.copies += 1;
    const ready = this.order.copy(count, { key: false, data });
    if (ready.length) directVideoStats.copiesFirst += 1;
    for (const next of ready) this.decode(next);
  }

  private decode({ key, data }: Encoded) {
    const decoder = this.decoder;
    if (this.closed || !decoder || decoder.state !== "configured") return;
    // Every frame builds on the one before it, so none may be left out: a short pile-up is decoded and `show` drops the
    // late pictures. A decoder this far behind will not catch up, and no keyframe comes unasked, so the ordinary track
    // takes over.
    if (decoder.decodeQueueSize > BEHIND_MAX) {
      this.fail("decoder too far behind");
      return;
    }
    // This page's own clock: a copy does not carry the video's timestamp.
    const timestamp = Math.max(
      this.timestamp + 1,
      Math.round(performance.now() * 1000),
    );
    this.timestamp = timestamp;
    try {
      noteTime(timestamp, "received");
      // The chunk copies the bytes, so the frame can be passed on to the browser unchanged.
      decoder.decode(
        new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp, data }),
      );
    } catch (error) {
      this.fail("decode: " + String(error));
    }
  }

  private show(frame: VideoFrame) {
    directVideoStats.decoded += 1;
    noteTime(frame.timestamp, "decoded");
    const writer = this.writer;
    if (this.closed || !writer || !this.generator) {
      frame.close();
      return;
    }
    // A writer that cannot keep up drops the picture instead of queueing it (a late picture is worse than none). The
    // first one always goes: nothing reads the track until it is shown.
    if (this.shown && (writer.desiredSize ?? 1) <= 0) {
      directVideoStats.dropped += 1;
      frame.close();
      return;
    }
    directVideoStats.shown += 1;
    writer.write(frame).catch((error) => this.fail("show: " + String(error)));
    if (!this.shown) {
      this.shown = true;
      this.events.stream(new MediaStream([this.generator]));
    }
  }

  private fail(reason: string) {
    if (this.closed) return;
    directVideoStats.failure = reason;
    this.close();
    this.events.failed();
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    try {
      if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    } catch {
      // Already closed.
    }
    this.writer?.close().catch(() => undefined);
    this.generator?.stop();
  }
}

/**
 * Takes the receiver's encoded frames: each goes to `direct` (when there is one) and then on to the browser. Returns
 * false if the receiver offers no encoded streams.
 */
export function tapEncodedFrames(
  receiver: RTCRtpReceiver,
  direct: () => DirectVideo | null,
): boolean {
  const create = (
    receiver as RTCRtpReceiver & {
      createEncodedStreams?: () => {
        readable: ReadableStream<EncodedFrame>;
        writable: WritableStream<EncodedFrame>;
      };
    }
  ).createEncodedStreams;
  if (typeof create !== "function") return false;
  let streams;
  try {
    streams = create.call(receiver);
  } catch (error) {
    directVideoStats.failure = "encoded streams: " + String(error);
    return false;
  }
  const { readable, writable } = streams;
  directVideoStats.tapped = true;
  readable
    .pipeThrough(
      new TransformStream<EncodedFrame, EncodedFrame>({
        transform(frame, controller) {
          direct()?.feed(frame);
          controller.enqueue(frame);
        },
      }),
    )
    .pipeTo(writable)
    .catch((error) => {
      directVideoStats.failure ||= "pipe: " + String(error);
    });
  return true;
}
