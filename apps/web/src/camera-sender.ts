// The viewer's camera for the computer (roadmap M6, ADR 0073): the browser's own camera, encoded once as H.264 with
// WebCodecs and sent in small parts on the `beacon-camera-v1` channel, which neither orders nor resends. The computer
// answers only to ask for a keyframe. A slow connection drops frames instead of falling behind. The camera's light goes
// out on every end path: close() stops the track.

export const CAMERA_HEADER = 16;
export const CAMERA_MAX_PART = 60 * 1024;
export const CAMERA_MAX_PARTS = 8;
/** More than this still waiting to leave and the next frame is dropped. */
export const CAMERA_MAX_BUFFERED = 256 * 1024;
const KEYFRAME_MS = 2000;
const FRAME_RATE = 30;

export type CameraFrame = {
  number: number;
  key: boolean;
  width: number;
  height: number;
  timeMs: number;
};

/** One encoded frame as the messages that carry it (layout in camera_wire.rs), or null when it is too large. */
export function cameraParts(
  frame: CameraFrame,
  bytes: Uint8Array,
): Uint8Array<ArrayBuffer>[] | null {
  const parts = Math.ceil(bytes.length / CAMERA_MAX_PART);
  if (parts < 1 || parts > CAMERA_MAX_PARTS) return null;
  return Array.from({ length: parts }, (_, part) => {
    const piece = bytes.subarray(
      part * CAMERA_MAX_PART,
      (part + 1) * CAMERA_MAX_PART,
    );
    const message = new Uint8Array(CAMERA_HEADER + piece.length);
    const header = new DataView(message.buffer);
    message.set([1, frame.key ? 1 : 0, part, parts]);
    header.setUint32(4, frame.number, true);
    header.setUint16(8, frame.width, true);
    header.setUint16(10, frame.height, true);
    header.setUint32(12, frame.timeMs >>> 0, true);
    message.set(piece, CAMERA_HEADER);
    return message;
  });
}

/** Whether to send this frame, and whether it must be a keyframe. */
export function nextCameraFrame(state: {
  buffered: number;
  waiting: number;
  keyWanted: boolean;
  sinceKeyMs: number;
}): "drop" | "key" | "delta" {
  if (state.buffered > CAMERA_MAX_BUFFERED || state.waiting > 2) return "drop";
  return state.keyWanted || state.sinceKeyMs >= KEYFRAME_MS ? "key" : "delta";
}

type TrackProcessor = { readable: ReadableStream<VideoFrame> };
type TrackProcessorConstructor = new (init: {
  track: MediaStreamTrack;
  maxBufferSize?: number;
}) => TrackProcessor;
const trackProcessor = () =>
  (globalThis as { MediaStreamTrackProcessor?: TrackProcessorConstructor })
    .MediaStreamTrackProcessor;

export function cameraSupported(): boolean {
  return (
    typeof globalThis.VideoEncoder === "function" &&
    typeof trackProcessor() === "function" &&
    typeof globalThis.navigator?.mediaDevices?.getUserMedia === "function"
  );
}

/** Asks the browser for its camera; its own permission prompt is a consent the computer cannot get around. */
export function openCamera(): Promise<MediaStream> {
  return navigator.mediaDevices.getUserMedia({
    audio: false,
    video: {
      width: { ideal: 1280, max: 1280 },
      height: { ideal: 720, max: 720 },
      frameRate: { ideal: FRAME_RATE, max: FRAME_RATE },
    },
  });
}

/** Why the browser gave no camera, and what to do about it. */
export function cameraProblem(error: unknown): string {
  switch (error instanceof Error ? error.name : "") {
    case "NotAllowedError":
      return "Camera blocked. Allow it from the icon beside the address, then try again.";
    case "NotFoundError":
      return "No camera found on this device.";
    case "NotReadableError":
      return "Another app is using your camera. Close it there, then try again.";
    default:
      return "Your camera could not be started.";
  }
}

export class CameraSender {
  private encoder: VideoEncoder | null = null;
  private reader: ReadableStreamDefaultReader<VideoFrame> | null = null;
  private size = { width: 0, height: 0 };
  private number = 0;
  private keyWanted = true;
  private lastKey = 0;
  private closed = false;

  constructor(
    private readonly channel: RTCDataChannel,
    private readonly stream: MediaStream,
    private readonly ended: () => void,
  ) {
    channel.binaryType = "arraybuffer";
    // The computer sends one thing: a lost frame needs a new keyframe.
    channel.onmessage = () => {
      this.keyWanted = true;
    };
    channel.onclose = () => this.finish();
    const track = stream.getVideoTracks()[0];
    const Processor = trackProcessor();
    if (!track || !Processor) {
      queueMicrotask(() => this.finish());
      return;
    }
    // Unplugged, or taken back in the browser's own controls.
    track.addEventListener("ended", () => this.finish());
    this.reader = new Processor({
      track,
      maxBufferSize: 1,
    }).readable.getReader();
    void this.run(this.reader);
  }

  private async run(reader: ReadableStreamDefaultReader<VideoFrame>) {
    try {
      while (!this.closed) {
        const { done, value: frame } = await reader.read();
        if (done) break;
        try {
          if (!this.closed && this.channel.readyState === "open")
            this.encode(frame);
        } finally {
          frame.close();
        }
      }
    } catch {
      // The camera or the encoder failed: the camera ends below.
    }
    this.finish();
  }

  private encode(frame: VideoFrame) {
    // H.264 needs even sizes; a camera's own sizes are even already.
    const width = frame.displayWidth & ~1;
    const height = frame.displayHeight & ~1;
    // Some cameras ignore the size asked for; the computer would refuse a larger picture.
    if (width > 1280 || height > 720) throw new Error("Camera picture too big");
    if (this.size.width !== width || this.size.height !== height) {
      // A new encoder for a new size, so no frame is ever labelled with the other one.
      if (this.encoder) this.encoder.close();
      this.encoder = new VideoEncoder({
        output: (chunk) => this.send(chunk, width, height),
        error: () => this.finish(),
      });
      this.encoder.configure({
        codec: "avc1.42001f",
        width,
        height,
        bitrate: 1_500_000,
        framerate: FRAME_RATE,
        latencyMode: "realtime",
        avc: { format: "annexb" },
      });
      this.size = { width, height };
      this.keyWanted = true;
    }
    const now = performance.now();
    const next = nextCameraFrame({
      buffered: this.channel.bufferedAmount,
      waiting: this.encoder!.encodeQueueSize,
      keyWanted: this.keyWanted,
      sinceKeyMs: now - this.lastKey,
    });
    // Dropped before encoding, so the frames that are sent still follow each other.
    if (next === "drop") return;
    if (next === "key") {
      this.keyWanted = false;
      this.lastKey = now;
    }
    this.encoder!.encode(frame, { keyFrame: next === "key" });
  }

  private send(chunk: EncodedVideoChunk, width: number, height: number) {
    if (this.closed || this.channel.readyState !== "open") return;
    const bytes = new Uint8Array(chunk.byteLength);
    chunk.copyTo(bytes);
    const parts = cameraParts(
      {
        number: ++this.number,
        key: chunk.type === "key",
        width,
        height,
        timeMs: Math.round(chunk.timestamp / 1000),
      },
      bytes,
    );
    if (!parts) {
      this.keyWanted = true;
      return;
    }
    for (const part of parts) this.channel.send(part);
  }

  private finish() {
    if (this.closed) return;
    this.close();
    this.ended();
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    for (const track of this.stream.getTracks()) track.stop();
    void this.reader?.cancel().catch(() => undefined);
    this.channel.onmessage = null;
    this.channel.onclose = null;
    try {
      this.channel.close();
    } catch {
      // Already closed.
    }
    if (this.encoder && this.encoder.state !== "closed") this.encoder.close();
  }
}
