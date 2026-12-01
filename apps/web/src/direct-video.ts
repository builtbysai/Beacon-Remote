// The direct video path (ADR 0071 step 5): the computer sends its encoded frames on an unordered data channel of the
// same peer connection, and this page decodes them with WebCodecs and shows each one the moment it is decoded, through a
// generated track on the same video element. This skips the browser's jitter buffer, which held frames 55–280 ms on
// the lab path although the page asks for zero. The RTP video track stays as the fallback: any error here goes back to it.

/** The data channel's label; the computer opens it only after this page asked (`direct_video`). */
export const DIRECT_VIDEO_LABEL = "beacon-signin-video-v1";

const MAGIC = 0x42;
const VERSION = 1;
export const FRAGMENT_HEADER = 12;
const MAX_FRAGMENT_PAYLOAD = 64 * 1024;
const MAX_FRAGMENTS = 2048;
const MAX_FRAME_BYTES = 8 * 1024 * 1024;
/** Frames being assembled at once; more means the channel is losing fragments. */
const MAX_PARTIAL = 8;
/** A frame that completed while an earlier one is still missing waits this long for it, then the picture restarts. */
export const GAP_WAIT_MS = 60;

export type Fragment = {
  key: boolean;
  frame: number;
  index: number;
  count: number;
  payload: Uint8Array;
};

/**
 * One fragment: 12-byte header (0x42, version 1, flags with bit 0 = keyframe, a zero byte, frame number u32, fragment
 * index u16, fragment count u16, all big-endian) and a non-empty payload. Anything else is refused.
 */
export function parseFragment(data: ArrayBuffer): Fragment | null {
  if (
    !(data instanceof ArrayBuffer) ||
    data.byteLength <= FRAGMENT_HEADER ||
    data.byteLength > FRAGMENT_HEADER + MAX_FRAGMENT_PAYLOAD
  )
    return null;
  const view = new DataView(data);
  const flags = view.getUint8(2);
  if (
    view.getUint8(0) !== MAGIC ||
    view.getUint8(1) !== VERSION ||
    (flags & ~1) !== 0 ||
    view.getUint8(3) !== 0
  )
    return null;
  const frame = view.getUint32(4);
  const index = view.getUint16(8);
  const count = view.getUint16(10);
  if (count === 0 || count > MAX_FRAGMENTS || index >= count) return null;
  return {
    key: (flags & 1) === 1,
    frame,
    index,
    count,
    payload: new Uint8Array(data, FRAGMENT_HEADER),
  };
}

/** Builds a fragment (the computer does this; here for tests). */
export function fragment(
  key: boolean,
  frame: number,
  index: number,
  count: number,
  payload: Uint8Array,
): ArrayBuffer {
  const out = new Uint8Array(FRAGMENT_HEADER + payload.length);
  const view = new DataView(out.buffer);
  view.setUint8(0, MAGIC);
  view.setUint8(1, VERSION);
  view.setUint8(2, key ? 1 : 0);
  view.setUint32(4, frame);
  view.setUint16(8, index);
  view.setUint16(10, count);
  out.set(payload, FRAGMENT_HEADER);
  return out.buffer;
}

export type Frame = { frame: number; key: boolean; data: Uint8Array };

type Partial = {
  key: boolean;
  count: number;
  parts: (Uint8Array | undefined)[];
  have: number;
  bytes: number;
};

/**
 * Puts fragments back into whole frames and hands them out in order. A missing frame is waited for briefly; if it does
 * not come, everything up to the next keyframe is dropped and `keyframe` is asked for once (a delta frame cannot be
 * decoded without the one before it).
 */
export class FrameAssembler {
  private partial = new Map<number, Partial>();
  private complete = new Map<number, Frame>();
  private next: number | null = null;
  private waitingForKey = true;
  private gapSince: number | null = null;

  constructor(
    private readonly keyframe: () => void,
    private readonly now: () => number = () => performance.now(),
  ) {}

  /** False if the fragment breaks the rules (the caller ends the direct path). */
  push(piece: Fragment): Frame[] | null {
    if (this.next !== null && piece.frame < this.next) return []; // late: already passed
    let entry = this.partial.get(piece.frame);
    if (!entry) {
      if (this.complete.has(piece.frame)) return [];
      if (this.partial.size >= MAX_PARTIAL) this.lost();
      entry = {
        key: piece.key,
        count: piece.count,
        parts: new Array<Uint8Array | undefined>(piece.count),
        have: 0,
        bytes: 0,
      };
      this.partial.set(piece.frame, entry);
    }
    if (entry.count !== piece.count || entry.key !== piece.key) return null;
    if (entry.parts[piece.index]) return [];
    entry.bytes += piece.payload.length;
    if (entry.bytes > MAX_FRAME_BYTES) return null;
    entry.parts[piece.index] = piece.payload;
    entry.have += 1;
    if (entry.have === entry.count) {
      this.partial.delete(piece.frame);
      const data = new Uint8Array(entry.bytes);
      let at = 0;
      for (const part of entry.parts) {
        data.set(part!, at);
        at += part!.length;
      }
      this.complete.set(piece.frame, {
        frame: piece.frame,
        key: entry.key,
        data,
      });
    }
    return this.drain();
  }

  /** Called now and then: a gap that has waited long enough restarts the picture from a keyframe. */
  tick(): Frame[] {
    return this.drain();
  }

  private drain(): Frame[] {
    const out: Frame[] = [];
    for (;;) {
      if (this.waitingForKey) {
        // Start (or restart) at the newest complete keyframe; anything before it is useless.
        const keys = [...this.complete.values()].filter((f) => f.key);
        if (!keys.length) {
          if (this.complete.size > MAX_PARTIAL) this.lost();
          return out;
        }
        const start = keys.reduce((a, b) => (b.frame > a.frame ? b : a));
        for (const frame of [...this.complete.keys()])
          if (frame < start.frame) this.complete.delete(frame);
        for (const frame of [...this.partial.keys()])
          if (frame < start.frame) this.partial.delete(frame);
        this.waitingForKey = false;
        this.next = start.frame;
      }
      const ready = this.complete.get(this.next!);
      if (ready) {
        this.complete.delete(ready.frame);
        out.push(ready);
        this.next = ready.frame + 1;
        this.gapSince = null;
        continue;
      }
      // The next frame is missing while a later one is complete: wait a little, then give up on it.
      if (this.complete.size > 0) {
        this.gapSince ??= this.now();
        if (
          this.now() - this.gapSince >= GAP_WAIT_MS ||
          this.complete.size > MAX_PARTIAL
        ) {
          this.lost();
          continue;
        }
      }
      return out;
    }
  }

  private lost() {
    if (!this.waitingForKey) this.keyframe();
    this.waitingForKey = true;
    this.gapSince = null;
    // Keep complete keyframes (the restart point); drop the rest.
    for (const [frame, entry] of this.complete)
      if (!entry.key) this.complete.delete(frame);
    for (const [frame, entry] of this.partial)
      if (!entry.key) this.partial.delete(frame);
  }
}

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

/** WebCodecs and a generated track are both needed (Chrome and Edge today); other browsers keep the RTP track. */
export function directVideoSupported(): boolean {
  return (
    typeof globalThis.VideoDecoder === "function" &&
    typeof globalThis.EncodedVideoChunk === "function" &&
    generatorConstructor() !== null
  );
}

/** Baseline H.264 up to level 5.1 (4K), in Annex B form as the computer's encoder writes it. */
const CODEC = "avc1.42E033";

export type DirectVideoEvents = {
  /** The first decoded picture: show this stream instead of the RTP one. */
  stream: (stream: MediaStream) => void;
  /** A frame was lost: the computer should send a keyframe. */
  keyframe: () => void;
  /** Something here failed: go back to the RTP track (and tell the computer). */
  failed: () => void;
};

/** Receives, decodes and shows the direct video. `close()` ends it; a failure calls `failed` once. */
export class DirectVideo {
  private decoder: VideoDecoder | null = null;
  private generator: Generator | null = null;
  private writer: WritableStreamDefaultWriter<VideoFrame> | null = null;
  private assembler: FrameAssembler;
  private timer: ReturnType<typeof setInterval>;
  private shown = false;
  private closed = false;

  constructor(
    private readonly channel: RTCDataChannel,
    private readonly events: DirectVideoEvents,
  ) {
    this.assembler = new FrameAssembler(() => events.keyframe());
    channel.binaryType = "arraybuffer";
    channel.onmessage = (event) => this.receive(event.data);
    channel.onclose = () => this.fail();
    channel.onerror = () => this.fail();
    this.timer = setInterval(() => this.decode(this.assembler.tick()), 20);
    void this.start();
  }

  private async start() {
    const Generator = generatorConstructor();
    if (!Generator) return this.fail();
    try {
      const support = await VideoDecoder.isConfigSupported({
        codec: CODEC,
        optimizeForLatency: true,
      });
      if (!support.supported || this.closed) return this.fail();
      this.generator = new Generator({ kind: "video" });
      this.writer = this.generator.writable.getWriter();
      this.decoder = new VideoDecoder({
        output: (frame) => this.show(frame),
        error: () => this.fail(),
      });
      this.decoder.configure({ codec: CODEC, optimizeForLatency: true });
    } catch {
      this.fail();
    }
  }

  private receive(data: unknown) {
    if (this.closed) return;
    const piece = data instanceof ArrayBuffer ? parseFragment(data) : null;
    if (!piece) return this.fail();
    const frames = this.assembler.push(piece);
    if (!frames) return this.fail();
    this.decode(frames);
  }

  private decode(frames: Frame[]) {
    const decoder = this.decoder;
    if (this.closed || !decoder || decoder.state !== "configured") return;
    for (const frame of frames) {
      // Far behind (a slow decoder): start again from the next keyframe rather than show old pictures late.
      if (decoder.decodeQueueSize > 6 && !frame.key) continue;
      try {
        decoder.decode(
          new EncodedVideoChunk({
            type: frame.key ? "key" : "delta",
            timestamp: frame.frame * 16_667,
            data: frame.data,
          }),
        );
      } catch {
        return this.fail();
      }
    }
  }

  private show(frame: VideoFrame) {
    const writer = this.writer;
    if (this.closed || !writer || !this.generator) {
      frame.close();
      return;
    }
    // A writer that cannot keep up drops the picture instead of queueing it (a late picture is worse than none).
    if ((writer.desiredSize ?? 1) <= 0) {
      frame.close();
      return;
    }
    writer.write(frame).catch(() => this.fail());
    if (!this.shown) {
      this.shown = true;
      this.events.stream(new MediaStream([this.generator]));
    }
  }

  private fail() {
    if (this.closed) return;
    this.close();
    this.events.failed();
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    clearInterval(this.timer);
    this.channel.onmessage = null;
    this.channel.onclose = null;
    this.channel.onerror = null;
    try {
      this.channel.close();
    } catch {
      // Already closed.
    }
    try {
      if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    } catch {
      // Already closed.
    }
    this.writer?.close().catch(() => undefined);
    this.generator?.stop();
  }
}
