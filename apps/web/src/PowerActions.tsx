import { useEffect, useRef, useState } from "react";
import type { Machine, PowerAction } from "@beacon-remote/protocol";
import { api } from "./api.js";

type Action = PowerAction | "restart";

const LABELS: Record<Action, string> = {
  lock: "Lock",
  sleep: "Sleep",
  signout: "Sign out",
  restart: "Restart",
};
const DONE: Record<Action, string> = {
  lock: "Locking…",
  sleep: "Going to sleep…",
  signout: "Signing out. An open program can hold it up.",
  restart: "Restarting in 30 seconds. It can be cancelled at the computer.",
};
const question = (action: Action, machine: Machine) =>
  action === "sleep"
    ? machine.wakeable
      ? "Sleep now? You can try to wake it from here."
      : "Sleep now? You can’t wake it from here: no other device of yours is on in its network."
    : action === "signout"
      ? "Sign out of Windows? This closes the programs there."
      : "Restart in 30 seconds? Unsaved work is lost.";

/** Lock, sleep, sign out or restart a computer without connecting to it (ADR 0102). */
export function PowerActions({
  machine,
  disabled,
  onRestart,
}: {
  machine: Machine;
  disabled: boolean;
  onRestart?: (previousInstance: string | null) => void;
}) {
  const [asking, setAsking] = useState<Action | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [failed, setFailed] = useState(false);
  const [reconnect, setReconnect] = useState(true);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  // Locked, asleep or gone: the page says so itself by now.
  useEffect(() => setNote(""), [machine.online, machine.bootState]);

  async function run(action: Action) {
    setBusy(true);
    setFailed(false);
    setNote("");
    try {
      const result = await api<{ hostInstanceId?: string | null }>(
        `machines/${machine.id}/${action}`,
        {},
      );
      if (action === "restart" && reconnect && mounted.current)
        onRestart?.(result.hostInstanceId ?? null);
      setNote(DONE[action]);
      setAsking(null);
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  // An app that reports its health can do all of these. Windows signs nobody out while it is locked.
  const unlocked = machine.health && machine.online;
  const actions: Action[] = [
    ...(unlocked ? (["lock"] as const) : []),
    ...(machine.health?.canSleep ? (["sleep"] as const) : []),
    ...(unlocked ? (["signout"] as const) : []),
    "restart",
  ];
  return (
    <div className="power-actions">
      {asking ? (
        <>
          <p>{question(asking, machine)}</p>
          {asking === "restart" && onRestart && (
            <label className="check-line">
              <input
                type="checkbox"
                checked={reconnect}
                disabled={busy}
                onChange={(event) => setReconnect(event.target.checked)}
              />
              Reconnect when it’s back
            </label>
          )}
          <div className="actions">
            <button disabled={busy} onClick={() => void run(asking)}>
              {LABELS[asking]}
            </button>
            <button
              className="secondary"
              disabled={busy}
              onClick={() => setAsking(null)}
            >
              Cancel
            </button>
          </div>
        </>
      ) : (
        <div className="actions">
          {actions.map((action) => (
            <button
              key={action}
              className="secondary"
              disabled={disabled || busy}
              // Locking loses nothing, so it asks nothing.
              onClick={() =>
                action === "lock" ? void run(action) : setAsking(action)
              }
            >
              {LABELS[action]}
              {action === "lock" ? "" : "…"}
            </button>
          ))}
        </div>
      )}
      {note && (
        <p className="note" role="status">
          {note}
        </p>
      )}
      {failed && (
        <p className="error" role="alert">
          That didn’t work. Try again.
        </p>
      )}
    </div>
  );
}
