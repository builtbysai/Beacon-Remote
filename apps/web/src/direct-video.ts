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
  skipped: 0,
  dropped: 0,
  tapped: false,
  failure: "",
};
(globalThis as { __beaconDirectVideo?: unknown }).__beaconDirectVideo =
  directVideoStats;
/** When each recent frame was received and decoded (by its timestamp), for the lab's latency run; times only. */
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

/**
 * Which frames can be decoded: from a keyframe on, each one following the last. After a gap (a frame the network lost
 * for good) nothing is decoded until the next keyframe, which the browser's own decoder asks the computer for.
 */
export class FrameGate {
  private waiting = true;
  private last: number | null = null;

  accept(key: boolean, frameId: number | undefined): boolean {
    if (key) {
      this.waiting = false;
      this.last = frameId ?? null;
      return true;
    }
    if (this.waiting) return false;
    if (frameId !== undefined && this.last !== null) {
      if (frameId <= this.last) return false; // repeated or out of order: already past it
      if (frameId !== this.last + 1) {
        this.waiting = true;
        return false;
      }
    }
    this.last = frameId ?? this.last;
    return true;
  }
}

/** Baseline H.264 up to level 5.1 (4K), in Annex B form as the computer's encoder writes it. */
const CODEC = "avc1.42E033";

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

/** Decodes and shows the encoded frames it is fed. `close()` ends it; a failure calls `failed` once. */
export class DirectVideo {
  private decoder: VideoDecoder | null = null;
  private generator: Generator | null = null;
  private writer: WritableStreamDefaultWriter<VideoFrame> | null = null;
  private readonly gate = new FrameGate();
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
    const decoder = this.decoder;
    if (this.closed || !decoder || decoder.state !== "configured") return;
    if (frame.type === "empty") return;
    directVideoStats.frames += 1;
    const key = frame.type === "key";
    let frameId: number | undefined;
    try {
      frameId = frame.getMetadata?.().frameId;
    } catch {
      frameId = undefined;
    }
    // Far behind (a slow decoder): wait for the next keyframe rather than show old pictures late.
    if (
      !this.gate.accept(key, frameId) ||
      (!key && decoder.decodeQueueSize > 4)
    ) {
      directVideoStats.skipped += 1;
      return;
    }
    try {
      noteTime(frame.timestamp, "received");
      // The chunk copies the bytes, so the frame can be passed on to the browser unchanged.
      decoder.decode(
        new EncodedVideoChunk({
          type: key ? "key" : "delta",
          timestamp: frame.timestamp,
          data: frame.data,
        }),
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
