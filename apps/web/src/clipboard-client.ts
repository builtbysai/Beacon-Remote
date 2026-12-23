// The viewer's side of the `beacon-clipboard-v1` channel (ADR 0060). The computer decides what may move: its own
// setting is Off, Button only or Automatic, announced here as a `mode` message whenever it changes. A write needs the
// person at the computer to have approved it for this connection (Automatic counts as approval); the computer says
// "needs-approval" and the viewer then asks for the Clipboard permission. Contents are never logged.

export type ClipboardMode = "off" | "button" | "auto";

/** The largest image (PNG bytes) sent or taken in either direction; the computer refuses more. */
export const MAX_IMAGE_BYTES = 1_500_000;
/** Base64 characters of image per message. */
const IMAGE_PART = 48_000;

/** The most characters one write may carry; the computer refuses more. */
export const MAX_WRITE_CHARS = 8_000;

export class ClipboardRefused extends Error {
  constructor(readonly reason: string) {
    super(
      reasonText[reason] ??
        `The computer refused the clipboard request (${reason}).`,
    );
  }
}

const reasonText: Record<string, string> = {
  off: "Clipboard sharing is off on this computer.",
  paused: "Sharing is paused on the computer.",
  "needs-control": "Clipboard sharing needs control of the computer.",
  "needs-approval": "The computer has not allowed this yet.",
  "too-long": `That text is longer than ${MAX_WRITE_CHARS.toLocaleString()} characters.`,
  "too-fast": "Wait a moment, then try again.",
  unavailable: "The computer's clipboard is busy. Try again.",
  invalid: "The computer could not read that request.",
};

export type ClipboardTransport = {
  readonly open: boolean;
  send(text: string): void;
};

export type ClipboardEvents = {
  /** The computer's setting, when the channel opens and whenever the person there changes it. */
  mode(mode: ClipboardMode, approved: boolean): void;
  /** Text (and its formatting, when sent) the computer pushed because Automatic is on and something was copied there. */
  pushed(text: string, truncated: boolean, html?: string): void;
  /** A PNG image the computer pushed (Automatic). Given only by pages that can put images on the clipboard; with it the
   * client tells the computer it takes images. */
  pushedImage?(png: Blob): void;
};

const toBase64 = (bytes: Uint8Array) => {
  let binary = "";
  for (let at = 0; at < bytes.length; at += 0x8000)
    binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(binary);
};
const fromBase64 = (text: string) => {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++)
    bytes[index] = binary.charCodeAt(index);
  return bytes;
};

type Pending = {
  resolve: (reply: Record<string, unknown>) => void;
  reject: (error: Error) => void;
};

const modes: readonly string[] = ["off", "button", "auto"];

export class ClipboardClient {
  private queue: Pending[] = [];
  /** The computer said it moves images (newer computers only). */
  private computerImages = false;
  /** The computer can put files it just received on its clipboard (newer computers only). */
  private computerFiles = false;
  /** An image arriving in pieces: whether it answers a read or was pushed, and what has come so far. */
  private incoming: {
    size: number;
    auto: boolean;
    parts: string[];
    length: number;
  } | null = null;
  constructor(
    private readonly transport: ClipboardTransport,
    private readonly events: ClipboardEvents,
  ) {}

  /** Every text message from the computer on the clipboard channel. */
  receive(text: string): void {
    let reply: Record<string, unknown>;
    try {
      reply = JSON.parse(text);
    } catch {
      this.queue
        .shift()
        ?.reject(new Error("The computer sent an unreadable reply."));
      return;
    }
    // Messages the computer sends on its own never answer a request.
    if (reply.type === "mode") {
      this.computerImages = reply.images === true;
      this.computerFiles = reply.files === true;
      if (typeof reply.mode === "string" && modes.includes(reply.mode))
        this.events.mode(reply.mode as ClipboardMode, reply.approved === true);
      return;
    }
    // An image announced, then its pieces; only a page that takes images asked for them.
    const image = reply.image as { mime?: unknown; size?: unknown } | undefined;
    if (reply.type === "clipboard" && image && this.events.pushedImage) {
      const size = Number(image.size);
      this.incoming =
        image.mime === "image/png" &&
        Number.isSafeInteger(size) &&
        size > 0 &&
        size <= MAX_IMAGE_BYTES
          ? { size, auto: reply.auto === true, parts: [], length: 0 }
          : null;
      if (!this.incoming && reply.auto !== true)
        this.queue
          .shift()
          ?.reject(new Error("The computer's image is too large to copy."));
      return;
    }
    if (reply.type === "image-part") {
      const incoming = this.incoming;
      if (!incoming || typeof reply.data !== "string") return;
      incoming.parts.push(reply.data);
      incoming.length += reply.data.length;
      if (incoming.length > Math.ceil(incoming.size / 3) * 4 + 4) {
        this.incoming = null;
        if (!incoming.auto)
          this.queue
            .shift()
            ?.reject(new Error("The computer sent a broken image."));
        return;
      }
      if (reply.more === true) return;
      this.incoming = null;
      let png: Blob;
      try {
        const bytes = fromBase64(incoming.parts.join(""));
        if (bytes.length !== incoming.size) throw new Error();
        png = new Blob([bytes], { type: "image/png" });
      } catch {
        if (!incoming.auto)
          this.queue
            .shift()
            ?.reject(new Error("The computer sent a broken image."));
        return;
      }
      if (incoming.auto) this.events.pushedImage?.(png);
      else
        this.queue.shift()?.resolve({
          type: "clipboard",
          text: "",
          truncated: false,
          image: png,
        });
      return;
    }
    if (reply.type === "clipboard" && reply.auto === true) {
      if (typeof reply.text === "string")
        this.events.pushed(
          reply.text,
          reply.truncated === true,
          typeof reply.html === "string" ? reply.html : undefined,
        );
      return;
    }
    const pending = this.queue.shift();
    if (!pending) return;
    if (reply.type === "refused")
      pending.reject(new ClipboardRefused(String(reply.reason ?? "unknown")));
    else pending.resolve(reply);
  }

  close(): void {
    for (const pending of this.queue.splice(0))
      pending.reject(new Error("The clipboard connection ended."));
  }

  private run(
    message: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    if (!this.transport.open)
      return Promise.reject(new Error("Clipboard sharing is not connected."));
    return new Promise((resolve, reject) => {
      this.queue.push({ resolve, reject });
      this.transport.send(JSON.stringify(message));
    });
  }

  /** Asks the computer for its setting; it also announces it by itself when the channel opens. */
  hello(): void {
    if (this.transport.open)
      this.transport.send(
        JSON.stringify(
          this.events.pushedImage
            ? { op: "hello", images: true }
            : { op: "hello" },
        ),
      );
  }

  /** Sets the computer's clipboard, with formatting when given. Rejects with the computer's reason when it refuses. */
  async write(text: string, html?: string): Promise<void> {
    if (text.length === 0) throw new Error("There is nothing to send.");
    if ([...text].length > MAX_WRITE_CHARS)
      throw new ClipboardRefused("too-long");
    const reply = await this.run(
      html ? { op: "write", text, html } : { op: "write", text },
    );
    if (reply.type !== "written")
      throw new Error("The computer did not confirm the clipboard was set.");
  }

  /** Whether this computer can put files it just received on its clipboard. */
  get files(): boolean {
    return this.computerFiles;
  }

  /** Puts the last `count` files the computer received from this page on its clipboard (to paste in Explorer). */
  async writeFiles(count: number): Promise<void> {
    if (!this.computerFiles)
      throw new Error("This computer cannot do that yet.");
    const reply = await this.run({ op: "write-files", count });
    if (reply.type !== "written-files")
      throw new Error(
        "The computer did not confirm the files are on its clipboard.",
      );
  }

  /** Whether this computer and this page can move images. */
  get images(): boolean {
    return this.computerImages && Boolean(this.events.pushedImage);
  }

  /** Puts a PNG on the computer's clipboard. Rejects with the computer's reason when it refuses. */
  async writeImage(png: Blob): Promise<void> {
    if (!this.images) throw new Error("This computer cannot take images yet.");
    if (png.size === 0 || png.size > MAX_IMAGE_BYTES)
      throw new Error("That image is larger than 1.5 MB.");
    if (!this.transport.open)
      throw new Error("Clipboard sharing is not connected.");
    const encoded = toBase64(new Uint8Array(await png.arrayBuffer()));
    const pieces = Math.max(1, Math.ceil(encoded.length / IMAGE_PART));
    // One answer comes for the whole image: the last piece's, or the first refusal.
    const done = new Promise<Record<string, unknown>>((resolve, reject) =>
      this.queue.push({ resolve, reject }),
    );
    for (let index = 0; index < pieces; index++) {
      const data = encoded.slice(index * IMAGE_PART, (index + 1) * IMAGE_PART);
      const more = index + 1 < pieces;
      this.transport.send(
        JSON.stringify(
          index === 0
            ? { op: "write-image", size: png.size, data, more }
            : { op: "image-part", data, more },
        ),
      );
    }
    const reply = await done;
    if (reply.type !== "written-image")
      throw new Error("The computer did not confirm the image was set.");
  }

  /** Reads the computer's clipboard text, and its formatting when the computer sent it. */
  async read(): Promise<{
    text: string;
    truncated: boolean;
    html?: string;
    image?: Blob;
  }> {
    const reply = await this.run({ op: "read" });
    if (reply.type !== "clipboard" || typeof reply.text !== "string")
      throw new Error("The computer sent an unreadable clipboard.");
    if (reply.image instanceof Blob)
      return { text: "", truncated: false, image: reply.image };
    if (reply.unavailable === true)
      throw new Error("The computer has no text on its clipboard.");
    const html = typeof reply.html === "string" ? reply.html : undefined;
    return {
      text: reply.text,
      truncated: reply.truncated === true,
      ...(html ? { html } : {}),
    };
  }
}
