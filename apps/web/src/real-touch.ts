// Real touch for a computer that offers it (`touch` in its display message, roadmap M3): each finger on this screen
// becomes a finger on the computer's screen, as Windows' own touch input, instead of driving the mouse. Windows needs
// every finger in every frame, so each change sends the whole set; ids 0-9 stay with a finger while it is down.

export const MAX_FINGERS = 10;
/** A finger wobbles this far (client pixels) during a tap. On a phone that is many pixels of the computer's screen,
 * enough for Windows to see a drag, so the finger holds still there until it has clearly moved. */
const STILL = 8;

export type TouchPhase = "down" | "move" | "up";
export type TouchContact = {
  id: number;
  x: number;
  y: number;
  phase: TouchPhase;
};

export class RealTouch {
  /** Pointer id from the browser to the finger's id and its last position on the computer's screen. */
  private fingers = new Map<
    number,
    {
      id: number;
      x: number;
      y: number;
      from: { x: number; y: number };
      moving: boolean;
    }
  >();

  /** The frame to send for this change, or null when it changes nothing (an eleventh finger, an unknown one). */
  handle(
    kind: "down" | "move" | "up" | "cancel",
    pointerId: number,
    point: { x: number; y: number } | null,
    /** The same place on this screen, which decides whether the finger moved. */
    client: { x: number; y: number },
  ): TouchContact[] | null {
    const known = this.fingers.get(pointerId);
    if (kind === "down") {
      if (known || !point || this.fingers.size >= MAX_FINGERS) return null;
      const used = new Set([...this.fingers.values()].map((f) => f.id));
      let id = 0;
      while (used.has(id)) id++;
      this.fingers.set(pointerId, {
        id,
        ...point,
        from: { ...client },
        moving: false,
      });
      return this.frame(pointerId, "down");
    }
    if (!known) return null;
    if (kind === "move") {
      if (!point || (point.x === known.x && point.y === known.y)) return null;
      if (
        !known.moving &&
        Math.hypot(client.x - known.from.x, client.y - known.from.y) < STILL
      )
        return null;
      known.moving = true;
      known.x = point.x;
      known.y = point.y;
      return this.frame(pointerId, "move");
    }
    // Up or cancel: lifted where it last was.
    const frame = this.frame(pointerId, "up");
    this.fingers.delete(pointerId);
    return frame;
  }

  /**
   * The fingers as they are, or null without any. A finger held still sends nothing by itself, and Windows takes a
   * finger it hears nothing of for gone: holding, its right-click, would never happen.
   */
  held(): TouchContact[] | null {
    return this.fingers.size ? this.frame(NaN, "move") : null;
  }

  /** Fingers are lifted on the computer by its own release; forget them here too. */
  clear(): void {
    this.fingers.clear();
  }

  private frame(changed: number, phase: TouchPhase): TouchContact[] {
    return [...this.fingers.entries()].map(([pointerId, finger]) => ({
      id: finger.id,
      x: finger.x,
      y: finger.y,
      phase: pointerId === changed ? phase : "move",
    }));
  }
}

export type PenPhase = "hover" | "down" | "move" | "up" | "leave";
export type PenSample = {
  x: number;
  y: number;
  /** 0..1 as the browser reports it. */
  pressure: number;
  tiltX: number;
  tiltY: number;
  barrel: boolean;
  eraser: boolean;
};
export type PenStep = Omit<PenSample, "pressure"> & {
  phase: PenPhase;
  /** 0..1024 as Windows counts it. */
  pressure: number;
};

/**
 * A pen for a computer that offers it: turns the browser's pen events into steps that always follow from where the
 * pen is (out of range, above the screen, or touching), so a missed event never sends one the computer refuses.
 */
export class PenTracker {
  private state: "away" | "hovering" | "touching" = "away";

  handle(
    kind: "down" | "move" | "up" | "leave",
    touching: boolean,
    sample: PenSample | null,
  ): PenStep[] {
    if (!sample) return [];
    const step = (phase: PenPhase): PenStep => ({
      ...sample,
      phase,
      pressure:
        phase === "down" || phase === "move"
          ? Math.round(Math.min(1, Math.max(0, sample.pressure)) * 1024)
          : 0,
      tiltX: Math.round(Math.min(90, Math.max(-90, sample.tiltX))),
      tiltY: Math.round(Math.min(90, Math.max(-90, sample.tiltY))),
    });
    const out: PenStep[] = [];
    const to = (phase: PenPhase) => {
      out.push(step(phase));
      this.state =
        phase === "down" || phase === "move"
          ? "touching"
          : phase === "leave"
            ? "away"
            : "hovering";
    };
    if (kind === "leave") {
      if (this.state === "touching") to("up");
      if (this.state === "hovering") to("leave");
      return out;
    }
    if (kind === "up") {
      if (this.state === "touching") to("up");
      return out;
    }
    const contact = kind === "down" || touching;
    if (contact) to(this.state === "touching" ? "move" : "down");
    else {
      if (this.state === "touching") to("up");
      to("hover");
    }
    return out;
  }

  /** The computer lifts and takes the pen away on its own release; forget it here too. */
  clear(): void {
    this.state = "away";
  }
}
