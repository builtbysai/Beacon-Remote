import { useEffect, useRef, useState } from "react";
import type { LockScreen } from "./lock-screen.js";
import { ViewerIcon } from "./viewer-icons.js";

const keys = [
  "1",
  "2",
  "3",
  "4",
  "5",
  "6",
  "7",
  "8",
  "9",
  "delete",
  "0",
  "enter",
];
const typed: Record<string, string> = { Backspace: "delete", Enter: "enter" };
const dots = [0, 1, 2, 3, 4, 5, 6, 7, 8];

/**
 * The phone's passcode, entered here because Android hides that screen from every picture. Each key goes straight to the
 * phone; nothing entered is kept.
 */
export function UnlockPad({
  screen,
  note,
  onSend,
  onClose,
}: {
  screen: LockScreen | null;
  note: string;
  onSend: (event: string, detail: unknown) => void;
  onClose: () => void;
}) {
  const [cells, setCells] = useState<number[]>([]);
  const [password, setPassword] = useState("");
  // The dots this one press has passed, or null while nothing is pressed.
  const stroke = useRef<number[] | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const lock = screen?.state === "pad" ? screen.lock : null;
  useEffect(() => {
    // The computer's own number keys work at once; a password has its field.
    if (lock !== "password") box.current?.focus();
  }, [lock]);
  // How many digits are in, never which.
  const [count, setCount] = useState(0);
  const press = (key: string) => {
    onSend("beacon-unlock-key", key);
    setCount((now) =>
      key === "enter" ? 0 : key === "delete" ? Math.max(0, now - 1) : now + 1,
    );
  };
  const draw = (pattern: number[]) => {
    onSend("beacon-unlock-pattern", pattern);
    setCells([]);
  };
  const add = (cell: number) =>
    setCells((now) => (now.includes(cell) ? now : [...now, cell]));
  const over = (x: number, y: number) => {
    const name = document.elementFromPoint(x, y)?.getAttribute("data-cell");
    if (!name || !stroke.current || stroke.current.includes(Number(name)))
      return;
    stroke.current.push(Number(name));
    add(Number(name));
  };
  const line =
    note ||
    (screen === null || screen.state === "no-pad"
      ? "Opening the lock screen…"
      : screen.state === "off"
        ? "Unlocking from afar is off on the phone."
        : screen.state === "not-locked"
          ? "The phone is not locked."
          : screen.message ||
            (lock === "pattern"
              ? "Draw your pattern"
              : lock === "password"
                ? "Enter your password"
                : "Enter your PIN"));
  return (
    <div
      ref={box}
      className="unlock-pad"
      role="dialog"
      aria-label="Unlock phone"
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key === "Escape") return onClose();
        const key = typed[event.key] ?? event.key;
        // A focused button answers Enter itself.
        if (
          lock !== "pin" ||
          !keys.includes(key) ||
          (event.key === "Enter" && event.target !== box.current)
        )
          return;
        event.preventDefault();
        press(key);
      }}
    >
      <button
        type="button"
        className="unlock-close"
        aria-label="Close"
        onClick={onClose}
      >
        <ViewerIcon name="end" />
      </button>
      <p role="status">{line}</p>
      {lock === "pin" && (
        <span className="unlock-count" aria-label={`${count} digits`}>
          {"•".repeat(Math.min(count, 16))}
        </span>
      )}
      {lock === "pin" && (
        <div className="unlock-keys">
          {keys.map((key) => (
            <button
              key={key}
              type="button"
              data-key={key}
              aria-label={
                key === "delete" ? "Delete" : key === "enter" ? "Enter" : key
              }
              onClick={() => press(key)}
            >
              {key === "delete" ? "⌫" : key === "enter" ? "↵" : key}
            </button>
          ))}
        </div>
      )}
      {lock === "pattern" && (
        <>
          <div
            className="unlock-dots"
            onPointerDown={(event) => {
              // A finger's press would otherwise stay with the first dot.
              (event.target as Element).releasePointerCapture?.(
                event.pointerId,
              );
              stroke.current = [];
              over(event.clientX, event.clientY);
            }}
            onPointerMove={(event) => over(event.clientX, event.clientY)}
            onPointerUp={() => {
              // Drawn in one go is sent on letting go; tapped dot by dot waits for Draw.
              const drawn = stroke.current ?? [];
              stroke.current = null;
              if (drawn.length > 1) draw([...cells]);
            }}
            onPointerLeave={() => {
              if (stroke.current) setCells([]);
              stroke.current = null;
            }}
          >
            {dots.map((cell) => (
              <button
                key={cell}
                type="button"
                data-cell={cell}
                aria-label={`Dot ${cell + 1}`}
                aria-pressed={cells.includes(cell)}
                onClick={(event) => {
                  // Only from a keyboard; a pointer was handled above.
                  if (event.detail === 0) add(cell);
                }}
              />
            ))}
          </div>
          <button
            type="button"
            className="unlock-draw"
            disabled={cells.length < 4}
            onClick={() => draw(cells)}
          >
            Draw
          </button>
        </>
      )}
      {lock === "password" && (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (!password) return;
            onSend("beacon-unlock-password", password);
            setPassword("");
          }}
        >
          <input
            type="password"
            autoComplete="off"
            aria-label="Phone password"
            maxLength={64}
            autoFocus
            value={password}
            onChange={(event) => setPassword(event.target.value)}
          />
          <button type="submit" disabled={!password}>
            Unlock
          </button>
        </form>
      )}
    </div>
  );
}
