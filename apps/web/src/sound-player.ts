// The computer's sound on the one connection (roadmap M5): 20 ms Opus packets on the `beacon-sound-v1` channel,
// decoded with WebCodecs and played on an AudioContext the page made when the person pressed Sound (browsers only
// start sound from a click). Each frame is scheduled a little ahead; a player that falls too far behind skips ahead
// instead of playing late.

/** How far ahead of now a frame is scheduled (absorbs arrival jitter). */
export const LEAD_SECONDS = 0.06;
/** More queued than this and the player starts again from now (late sound is worse than a gap). */
export const MAX_BEHIND_SECONDS = 0.25;

/** Where the next frame starts, given the clock now, where the last one ended and this frame's length. */
export function nextStart(now: number, queuedUntil: number): number {
  if (queuedUntil < now + 0.005 || queuedUntil > now + MAX_BEHIND_SECONDS)
    return now + LEAD_SECONDS;
  return queuedUntil;
}

export function soundSupported(): boolean {
  return (
    typeof globalThis.AudioDecoder === "function" &&
    typeof globalThis.EncodedAudioChunk === "function" &&
    typeof globalThis.AudioContext === "function"
  );
}

export class SoundPlayer {
  private decoder: AudioDecoder | null = null;
  private queuedUntil = 0;
  private timestamp = 0;
  private closed = false;

  constructor(
    private readonly channel: RTCDataChannel,
    private readonly context: AudioContext,
    private readonly failed: () => void,
  ) {
    channel.binaryType = "arraybuffer";
    channel.onmessage = (event) => this.receive(event.data);
    channel.onclose = () => this.close();
    try {
      this.decoder = new AudioDecoder({
        output: (data) => this.play(data),
        error: () => this.fail(),
      });
      this.decoder.configure({
        codec: "opus",
        sampleRate: 48_000,
        numberOfChannels: 2,
      });
    } catch {
      queueMicrotask(() => this.fail());
    }
  }

  private receive(data: unknown) {
    const decoder = this.decoder;
    if (this.closed || !decoder || decoder.state !== "configured") return;
    // One Opus packet per message, small (a few hundred bytes); anything else is not sound.
    if (
      !(data instanceof ArrayBuffer) ||
      data.byteLength === 0 ||
      data.byteLength > 4000
    )
      return;
    try {
      decoder.decode(
        new EncodedAudioChunk({
          type: "key",
          timestamp: (this.timestamp += 20_000),
          data,
        }),
      );
    } catch {
      this.fail();
    }
  }

  private play(data: AudioData) {
    try {
      if (this.closed) return;
      const buffer = this.context.createBuffer(
        data.numberOfChannels,
        data.numberOfFrames,
        data.sampleRate,
      );
      for (let channel = 0; channel < data.numberOfChannels; channel++)
        data.copyTo(buffer.getChannelData(channel), {
          planeIndex: channel,
          format: "f32-planar",
        });
      const source = this.context.createBufferSource();
      source.buffer = buffer;
      source.connect(this.context.destination);
      const start = nextStart(this.context.currentTime, this.queuedUntil);
      source.start(start);
      this.queuedUntil = start + buffer.duration;
    } catch {
      this.fail();
    } finally {
      data.close();
    }
  }

  private fail() {
    if (this.closed) return;
    this.close();
    this.failed();
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.channel.onmessage = null;
    this.channel.onclose = null;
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
  }
}
