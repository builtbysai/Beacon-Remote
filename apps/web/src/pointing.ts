import { parseDisplay, physicalPoint } from "./remote-input.js";

// The viewer's side of the `beacon-pointer-v1` channel (ADR 0108): moving over the picture points at the same place on
// the shared screen, and pressing draws there. Nothing here clicks or types on the computer.

/** No more marks a second than a screen shows. */
const GAP_MS = 14;

type Place = { x: number; y: number };

export class PointingClient {
  private display: { width: number; height: number } | null = null;
  private last = -Infinity;

  constructor(
    private readonly transport: {
      readonly open: boolean;
      send(text: string): void;
    },
    private readonly now: () => number = () => performance.now(),
  ) {}

  get size() {
    return this.display;
  }

  /** The computer says how large the shared screen is. True once it has. */
  receive(text: string): boolean {
    const display = parseDisplay(text);
    if (display)
      this.display = { width: display.width, height: display.height };
    return this.display !== null;
  }

  point(at: Place) {
    this.mark(at, "point", false);
  }

  draw(at: Place, start: boolean) {
    this.mark(at, "draw", start);
  }

  private mark(at: Place, type: "point" | "draw", start: boolean) {
    if (!this.display || !this.transport.open) return;
    const now = this.now();
    // The beginning of a line always goes: without it the line would hang on to the one before.
    if (!start && now - this.last < GAP_MS) return;
    this.last = now;
    const share = (value: number, size: number) =>
      Math.min(
        65535,
        Math.max(0, Math.round((value * 65535) / Math.max(1, size - 1))),
      );
    const x = share(at.x, this.display.width),
      y = share(at.y, this.display.height);
    try {
      this.transport.send(
        JSON.stringify(
          type === "draw" ? { type, x, y, start } : { type, x, y },
        ),
      );
    } catch {
      // The channel has just closed.
    }
  }
}

/** Takes the pointer over the picture for pointing until the returned function is called. The computer gets none of it. */
export function pointWith(
  client: PointingClient,
  stage: HTMLElement,
  video: HTMLVideoElement,
): () => void {
  let drawing: number | null = null;
  let begun = false;
  const place = (event: PointerEvent): Place | null =>
    client.size &&
    physicalPoint(
      event.clientX,
      event.clientY,
      video.getBoundingClientRect(),
      video.videoWidth,
      video.videoHeight,
      client.size.width,
      client.size.height,
    );
  const pointer = (event: Event) => {
    // Buttons that lie over the picture keep working.
    if ((event.target as Element).closest?.("button, a")) return;
    event.stopPropagation();
    if (!(event instanceof PointerEvent) || !event.isPrimary) return;
    if (event.type === "pointerdown") {
      if (event.button !== 0) return;
      event.preventDefault();
      drawing = event.pointerId;
      begun = false;
      stage.setPointerCapture(event.pointerId);
    } else if (event.type === "pointerup" || event.type === "pointercancel") {
      drawing = null;
      return;
    } else if (event.type !== "pointermove") return;
    const at = place(event);
    if (drawing === event.pointerId) {
      // Leaving the picture ends the line; coming back begins another.
      if (at) client.draw(at, !begun);
      begun = at !== null;
    } else if (at) client.point(at);
  };
  const menu = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
  };
  // Before the picture sees them, so that nothing reaches the computer as a click.
  const kinds = [
    "pointerdown",
    "pointermove",
    "pointerup",
    "pointercancel",
    "wheel",
    "touchstart",
    "touchmove",
  ];
  for (const kind of kinds) stage.addEventListener(kind, pointer, true);
  stage.addEventListener("contextmenu", menu, true);
  stage.classList.add("pointing");
  return () => {
    for (const kind of kinds) stage.removeEventListener(kind, pointer, true);
    stage.removeEventListener("contextmenu", menu, true);
    stage.classList.remove("pointing");
  };
}
