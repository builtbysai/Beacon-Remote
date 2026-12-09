// Real touch for a computer that offers it (`touch` in its display message, roadmap M3): each finger on this screen
// becomes a finger on the computer's screen, as Windows' own touch input, instead of driving the mouse. Windows needs
// every finger in every frame, so each change sends the whole set; ids 0-9 stay with a finger while it is down.

export const MAX_FINGERS = 10;

export type TouchPhase = "down" | "move" | "up";
export type TouchContact = {
  id: number;
  x: number;
  y: number;
  phase: TouchPhase;
};

export class RealTouch {
  /** Pointer id from the browser to the finger's id and its last position on the computer's screen. */
  private fingers = new Map<number, { id: number; x: number; y: number }>();

  /** The frame to send for this change, or null when it changes nothing (an eleventh finger, an unknown one). */
  handle(
    kind: "down" | "move" | "up" | "cancel",
    pointerId: number,
    point: { x: number; y: number } | null,
  ): TouchContact[] | null {
    const known = this.fingers.get(pointerId);
    if (kind === "down") {
      if (known || !point || this.fingers.size >= MAX_FINGERS) return null;
      const used = new Set([...this.fingers.values()].map((f) => f.id));
      let id = 0;
      while (used.has(id)) id++;
      this.fingers.set(pointerId, { id, ...point });
      return this.frame(pointerId, "down");
    }
    if (!known) return null;
    if (kind === "move") {
      if (!point || (point.x === known.x && point.y === known.y)) return null;
      known.x = point.x;
      known.y = point.y;
      return this.frame(pointerId, "move");
    }
    // Up or cancel: lifted where it last was.
    const frame = this.frame(pointerId, "up");
    this.fingers.delete(pointerId);
    return frame;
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
