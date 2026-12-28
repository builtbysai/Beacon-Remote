import { useEffect, useRef, useState } from "react";
import { Character, type Mood, type Tone } from "./Characters.js";

/** How far the face turns toward a point, -1 to 1 each way: quick at first, never past the edge of its screen. */
export function gaze(
  from: { x: number; y: number },
  to: { x: number; y: number },
): { x: number; y: number } {
  const x = to.x - from.x;
  const y = to.y - from.y;
  const far = Math.hypot(x, y);
  if (far < 1) return { x: 0, y: 0 };
  const turn = far / (far + 160);
  return { x: (x / far) * turn, y: (y / far) * turn };
}

const SLEEPY_MS = 25_000;

/**
 * The character on the sign-in page. It looks at the pointer, or at what is being typed; hides its eyes from a password;
 * looks worried at an error, dozes off when nothing happens and laughs when poked. Only for fun: it says nothing that is
 * not also in the page, never knows what was typed, and holds still under reduced motion.
 */
export function LiveCharacter({
  tone,
  worried,
  className,
}: {
  tone?: Tone;
  worried: boolean;
  className?: string;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [mood, setMood] = useState<Mood>("wave");
  const [poked, setPoked] = useState(0);
  const upset = useRef(worried);
  upset.current = worried;
  useEffect(() => {
    if (worried) setMood("worried");
  }, [worried]);
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const still = window.matchMedia("(prefers-reduced-motion: reduce)");
    let frame = 0;
    let sleepy: ReturnType<typeof setTimeout> | undefined;
    let target = { x: 0, y: 0 };
    const now = { x: 0, y: 0 };
    // Eases toward where it wants to look, and stops asking for frames once it is there.
    const step = () => {
      frame = 0;
      now.x += (target.x - now.x) * 0.18;
      now.y += (target.y - now.y) * 0.18;
      element.style.setProperty("--look-x", now.x.toFixed(3));
      element.style.setProperty("--look-y", now.y.toFixed(3));
      if (Math.abs(target.x - now.x) + Math.abs(target.y - now.y) > 0.004)
        frame = requestAnimationFrame(step);
    };
    const look = (point: { x: number; y: number } | null) => {
      if (still.matches) return;
      const own = element.getBoundingClientRect();
      target = point
        ? gaze(
            { x: own.left + own.width / 2, y: own.top + own.height * 0.42 },
            point,
          )
        : { x: 0, y: 0 };
      frame ||= requestAnimationFrame(step);
    };
    const field = () =>
      document.activeElement instanceof HTMLInputElement
        ? document.activeElement
        : null;
    /** The mood that fits what is going on. */
    const settle = () => {
      const input = field();
      setMood(
        input?.type === "password"
          ? "shy"
          : upset.current
            ? "worried"
            : input
              ? "awake"
              : "wave",
      );
    };
    const awake = () => {
      clearTimeout(sleepy);
      setMood((before) => {
        if (before === "asleep") setTimeout(settle, 700);
        return before === "asleep" ? "wow" : before;
      });
      sleepy = setTimeout(() => {
        look(null);
        if (!field()) setMood("asleep");
      }, SLEEPY_MS);
    };
    /** Along the field as it fills, about where the next letter goes. */
    const lookAtField = () => {
      const input = field();
      if (!input) return;
      const at = input.getBoundingClientRect();
      const filled = Math.min(1, input.value.length / 28);
      look({
        x: at.left + 24 + (at.width - 48) * filled,
        y: at.top + at.height / 2,
      });
    };
    const pointer = (event: PointerEvent) => {
      awake();
      look({ x: event.clientX, y: event.clientY });
    };
    const typed = () => {
      awake();
      lookAtField();
    };
    const focus = () => {
      awake();
      settle();
      lookAtField();
    };
    // After the next field has its focus.
    const blur = () => setTimeout(settle, 0);
    window.addEventListener("pointermove", pointer, { passive: true });
    window.addEventListener("pointerdown", pointer, { passive: true });
    document.addEventListener("input", typed);
    document.addEventListener("focusin", focus);
    document.addEventListener("focusout", blur);
    awake();
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(sleepy);
      window.removeEventListener("pointermove", pointer);
      window.removeEventListener("pointerdown", pointer);
      document.removeEventListener("input", typed);
      document.removeEventListener("focusin", focus);
      document.removeEventListener("focusout", blur);
    };
  }, []);
  // A poke: a squash, and a surprised laugh.
  useEffect(() => {
    if (!poked) return;
    setMood("happy");
    const timer = setTimeout(
      () => setMood(upset.current ? "worried" : "wave"),
      1100,
    );
    return () => clearTimeout(timer);
  }, [poked]);
  return (
    <div
      ref={box}
      className={`live-char ${className ?? ""}`.trim()}
      onPointerDown={() => setPoked((count) => count + 1)}
    >
      {/* A new key restarts the squash at every poke. */}
      <div key={poked} className={poked ? "poked" : undefined}>
        <Character tone={tone ?? "blue"} mood={mood} />
      </div>
    </div>
  );
}
