import { useEffect, useRef, useState, type RefObject } from "react";
import { WAITING_KEYS, type ScreenKeys } from "./remote-input.js";

// Keys a phone's keyboard does not have, most used first; the rest is a swipe away.
const KEYS: [string, string, string?][] = [
  ["Escape", "Esc", "Escape"],
  ["Tab", "Tab"],
  ["ControlLeft", "Ctrl", "Control"],
  ["AltLeft", "Alt"],
  ["ShiftLeft", "Shift"],
  ["MetaLeft", "Win", "Windows"],
  ["ArrowLeft", "←", "Left"],
  ["ArrowUp", "↑", "Up"],
  ["ArrowDown", "↓", "Down"],
  ["ArrowRight", "→", "Right"],
  ["Delete", "Del", "Delete"],
  ["Home", "Home"],
  ["End", "End"],
  ["PageUp", "PgUp", "Page up"],
  ["PageDown", "PgDn", "Page down"],
  ...Array.from({ length: 12 }, (_, n): [string, string] => [
    `F${n + 1}`,
    `F${n + 1}`,
  ]),
];

/** Shown while the on-screen keyboard is in use, right above it. */
export function KeyRow({
  video,
  onOpen,
}: {
  video: RefObject<HTMLVideoElement | null>;
  onOpen?: (open: boolean) => void;
}) {
  const [keys, setKeys] = useState<ScreenKeys>({ open: false, waiting: [] });
  const opened = useRef(onOpen);
  opened.current = onOpen;
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const changed = (event: Event) => {
      const next = (event as CustomEvent<ScreenKeys>).detail;
      setKeys(next);
      opened.current?.(next.open);
    };
    element.addEventListener("beacon-keys", changed);
    return () => element.removeEventListener("beacon-keys", changed);
  }, [video]);
  const row = useRef<HTMLDivElement>(null);
  // A phone's keyboard lies over the page: the row ends where it begins.
  useEffect(() => {
    const view = window.visualViewport;
    if (!keys.open || !view) return;
    const fit = () => {
      const covered = window.innerHeight - view.height - view.offsetTop;
      row.current?.style.setProperty(
        "bottom",
        `${view.scale === 1 ? Math.max(0, Math.round(covered)) : 0}px`,
      );
    };
    view.addEventListener("resize", fit);
    view.addEventListener("scroll", fit);
    fit();
    return () => {
      view.removeEventListener("resize", fit);
      view.removeEventListener("scroll", fit);
    };
  }, [keys.open]);
  if (!keys.open) return null;
  return (
    <div
      ref={row}
      className="key-row"
      role="toolbar"
      aria-label="More keys"
      // The on-screen keyboard stays open after a press here.
      onMouseDown={(event) => event.preventDefault()}
    >
      <div>
        {KEYS.map(([code, label, name]) => (
          <button
            key={code}
            type="button"
            aria-label={name}
            aria-pressed={
              WAITING_KEYS.has(code) ? keys.waiting.includes(code) : undefined
            }
            onClick={() =>
              video.current?.dispatchEvent(
                new CustomEvent("beacon-screen-key", { detail: code }),
              )
            }
          >
            {label}
          </button>
        ))}
      </div>
      <button
        type="button"
        onClick={() =>
          video.current?.dispatchEvent(new Event("beacon-keyboard"))
        }
      >
        Done
      </button>
    </div>
  );
}
