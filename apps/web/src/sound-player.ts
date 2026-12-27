// The computer's sound on the one connection (roadmap M5): 20 ms Opus packets on the `beacon-sound-v1` channel,
// decoded with WebCodecs and played on an AudioContext the page made when the person pressed Sound (browsers only
// start sound from a click). Each frame is scheduled right after the one before it, a little ahead of now. Sound that
// arrives unevenly makes the player wait longer before it starts again; sound that piles up is left out until the queue
// is short again. Two frames never play at once. A phone that stops the sound (a call, another app, the screen locked)
// gets it back as soon as it allows it, and a decoder that fails is replaced.
import { reportError } from "./error-reports.js";

/** How far ahead of now sound starts (absorbs arrival jitter), and how far that grows on an uneven connection. */
export const LEAD_SECONDS = 0.06;
const MOST_LEAD_SECONDS = 0.24;
/** This much more than the lead is waiting: leave frames out until the queue is back to the lead. */
const TOO_MUCH_SECONDS = 0.2;
/** Smooth this long: the lead shrinks one step again. */
const CALM_SECONDS = 20;

/** Decides when each frame plays. Times are the audio clock's, in seconds. */
export class SoundSchedule {
  private until = 0;
  private lead = LEAD_SECONDS;
  private skipping = false;
  private troubleAt = 0;

  /** Where this frame starts, or null to leave it out. */
  next(now: number, length: number): number | null {
    if (this.until > now + this.lead + TOO_MUCH_SECONDS) this.skipping = true;
    if (this.skipping) {
      if (this.until > now + this.lead) return null;
      this.skipping = false;
    }
    if (this.until < now) {
      // Ran dry. Just after playing, that is an uneven connection; after a pause it is only the next sound.
      if (this.until > 0 && now - this.until < 0.5) {
        this.lead = Math.min(MOST_LEAD_SECONDS, this.lead + 0.04);
        this.troubleAt = now;
      }
      this.until = now + this.lead;
    } else if (
      this.lead > LEAD_SECONDS &&
      now - this.troubleAt > CALM_SECONDS
    ) {
      this.lead = Math.max(LEAD_SECONDS, this.lead - 0.04);
      this.troubleAt = now;
    }
    const start = this.until;
    this.until += length;
    return start;
  }

  /** The clock stood still (the phone stopped the sound): nothing queued before is worth waiting for. */
  reset(): void {
    this.until = 0;
    this.skipping = false;
  }
}

/** This many decoder failures within ten seconds end the sound; fewer are recovered from. */
const MOST_FAILURES = 5;

export function soundSupported(): boolean {
  return (
    typeof globalThis.AudioDecoder === "function" &&
    typeof globalThis.EncodedAudioChunk === "function" &&
    typeof globalThis.AudioContext === "function"
  );
}

export class SoundPlayer {
  private decoder: AudioDecoder | null = null;
  private schedule = new SoundSchedule();
  private failures: number[] = [];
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
    context.addEventListener("statechange", this.wake);
    document.addEventListener("visibilitychange", this.wake);
    this.wake();
    this.startDecoder();
  }

  /** The phone may have stopped the sound; ask for it back. It refuses quietly while it may not play yet. */
  private wake = () => {
    if (this.closed || this.context.state === "running") return;
    this.schedule.reset();
    if (this.context.state !== "closed")
      void this.context.resume().catch(() => undefined);
  };

  private startDecoder() {
    try {
      this.decoder = new AudioDecoder({
        output: (data) => this.play(data),
        error: (error) => this.recover(error),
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

  private recover(error: unknown) {
    if (this.closed) return;
    reportError(error);
    const now = performance.now();
    this.failures = this.failures.filter((at) => now - at < 10_000);
    this.failures.push(now);
    if (this.failures.length >= MOST_FAILURES) {
      this.fail();
      return;
    }
    try {
      if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    } catch {
      // Already closed.
    }
    this.startDecoder();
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
    // Its clock stands still: frames queued now would all play at once later.
    if (this.context.state !== "running") return;
    try {
      decoder.decode(
        new EncodedAudioChunk({
          type: "key",
          timestamp: (this.timestamp += 20_000),
          data,
        }),
      );
    } catch (error) {
      this.recover(error);
    }
  }

  private play(data: AudioData) {
    try {
      if (this.closed || this.context.state !== "running") return;
      const start = this.schedule.next(
        this.context.currentTime,
        data.numberOfFrames / data.sampleRate,
      );
      if (start === null) return;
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
      source.start(start);
    } catch (error) {
      this.recover(error);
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
    this.context.removeEventListener("statechange", this.wake);
    document.removeEventListener("visibilitychange", this.wake);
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
