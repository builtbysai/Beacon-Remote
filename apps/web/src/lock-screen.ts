// Android hides the lock screen from every picture, so the phone says what it asks for and what line it shows. This checks
// one such message before the viewer uses it.
export type LockScreen = {
  state: "off" | "not-locked" | "no-pad" | "pad";
  lock: "pin" | "pattern" | "password";
  message: string;
};

export function lockScreenShape(message: unknown): LockScreen | null {
  if (message === null || typeof message !== "object") return null;
  const { state, lock, message: line } = message as Record<string, unknown>;
  if (state === "off" || state === "not-locked" || state === "no-pad")
    return { state, lock: "pin", message: "" };
  if (
    state !== "pad" ||
    (lock !== "pin" && lock !== "pattern" && lock !== "password") ||
    typeof line !== "string" ||
    line.length > 120
  )
    return null;
  return { state, lock, message: line };
}
