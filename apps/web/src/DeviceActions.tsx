import { useEffect, useRef, useState } from "react";
import type { Machine } from "@beacon-remote/protocol";
import { api } from "./api.js";

type Action = "disconnect" | "revoke" | "uninstall" | "restart";

// The three ways to take access away from a computer, kept distinct (ADR 0039): end what is happening now, remove its
// authority, or remove Beacon Remote from it as well.
export function DeviceActions({
  machine,
  onRevoke,
  onChanged,
  onRestart,
  onClear,
}: {
  machine: Machine;
  onRevoke: () => Promise<void>;
  onChanged: () => Promise<void>;
  onRestart?: (previousInstance: string | null) => void;
  /** Takes a removed computer off the list. */
  onClear: () => void;
}) {
  const [asking, setAsking] = useState<Action | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  const [reconnect, setReconnect] = useState(true);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const clear = (
    <button className="secondary" onClick={onClear}>
      Clear from list
    </button>
  );
  if (machine.uninstalledAt || machine.uninstallPending)
    return (
      <div className="inspector-revoke">
        <p className="note">
          {machine.removalStage === "verified"
            ? "This device reported that Beacon Remote was removed."
            : machine.removalStage === "unknown"
              ? "Access ended. Final cleanup status is unknown."
              : machine.uninstalledAt
                ? "Access ended. Cleanup was not verified."
                : machine.removalStage === "finalizing"
                  ? "Access ended. Waiting for final file deletion to be confirmed."
                  : machine.removalStage === "incomplete"
                    ? "Access ended. Cleanup is incomplete."
                    : "Access ended. Waiting for the device to come online and confirm cleanup."}
        </p>
        <div className="actions">{clear}</div>
      </div>
    );
  if (machine.temporary) return null;

  async function run(action: Action) {
    setBusy(true);
    setError("");
    setNote("");
    try {
      if (action === "revoke") await onRevoke();
      else {
        const result = await api<{
          online?: boolean;
          hostInstanceId?: string | null;
        }>(`machines/${machine.id}/${action}`, {});
        if (action === "restart" && reconnect && mounted.current)
          onRestart?.(result.hostInstanceId ?? null);
        setNote(
          action === "restart"
            ? "Restarting in 30 seconds. It can be cancelled at the computer."
            : action === "disconnect"
              ? "Session ended"
              : result.online
                ? "Access ended. Waiting for cleanup confirmation."
                : "Access ended. Removal is pending until the device reconnects.",
        );
        await onChanged();
      }
      setAsking(null);
    } catch {
      setError("That didn’t work. Try again.");
    } finally {
      setBusy(false);
    }
  }

  const copy: Record<Action, { label: string; text: string; go: string }> = {
    disconnect: {
      label: "Disconnect now",
      text: "End any session on this device.",
      go: "Disconnect",
    },
    revoke: {
      label: "Remove…",
      text: "Remove it from your account? You must add it again to connect.",
      go: "Remove",
    },
    restart: {
      label: "Restart…",
      text: "Restart in 30 seconds? Unsaved work can be lost.",
      go: "Restart",
    },
    uninstall: {
      label: "Remove and uninstall…",
      text: "Remove it and uninstall Beacon Remote? If it’s offline, it uninstalls next time it’s online.",
      go: "Remove and uninstall",
    },
  };
  return (
    <div className="inspector-revoke">
      {asking ? (
        <>
          <p>{copy[asking].text}</p>
          {asking === "restart" && onRestart && (
            <label>
              <input
                type="checkbox"
                checked={reconnect}
                disabled={busy}
                onChange={(event) => setReconnect(event.target.checked)}
              />
              Reconnect automatically when this device returns
              <span className="field-help"> Uses current permissions.</span>
            </label>
          )}
          <div className="actions">
            <button
              className={
                asking === "revoke" || asking === "uninstall" ? "danger" : ""
              }
              disabled={busy}
              onClick={() => void run(asking)}
            >
              {copy[asking].go}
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
          {machine.revokedAt && clear}
          {(machine.revokedAt
            ? (["uninstall"] as Action[])
            : ([
                ...(machine.online ? ["disconnect"] : []),
                ...(machine.online &&
                !machine.phone &&
                machine.accessMode === "trusted" &&
                machine.allowControl
                  ? ["restart"]
                  : []),
                "revoke",
                "uninstall",
              ] as Action[])
          ).map((action) => (
            <button
              key={action}
              className={
                action === "revoke" || action === "uninstall"
                  ? "secondary quiet-danger"
                  : "secondary"
              }
              onClick={() => setAsking(action)}
            >
              {copy[action].label}
            </button>
          ))}
        </div>
      )}
      {note && <p className="note">{note}</p>}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
