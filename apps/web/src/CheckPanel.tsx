import { useEffect, useState } from "react";
import { areas, type CheckClient, type CheckState } from "./check-client.js";

/** What is wrong with the computer, in words (ADR 0118). Nothing is kept after closing. */
export function CheckPanel({
  client,
  onClose,
}: {
  /** Null while its channel is on the way. */
  client: CheckClient | null;
  onClose: () => void;
}) {
  const [state, setState] = useState<CheckState>("opening");
  useEffect(() => {
    if (!client) return setState("opening");
    client.state = setState;
    return () => {
      client.state = () => {};
    };
  }, [client]);
  const done = typeof state === "object" ? state : null;
  return (
    <section
      className="terminal-panel check-panel"
      aria-label="Check"
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === "Escape" && !event.shiftKey) onClose();
      }}
    >
      <header>
        <strong>Check</strong>
        <span role="status">
          {state === "waiting"
            ? "Waiting until the computer is unlocked"
            : state === "closed"
              ? "The check is closed."
              : done
                ? done.findings.length
                  ? `${done.findings.length} found`
                  : "Nothing wrong found"
                : "Looking…"}
        </span>
        <button
          type="button"
          className="secondary"
          disabled={!done}
          onClick={() => {
            setState("working");
            client?.run();
          }}
        >
          Check again
        </button>
        <button type="button" className="secondary" onClick={onClose}>
          Close
        </button>
      </header>
      <div className="check-findings">
        {done && (
          <>
            <ul>
              {done.findings.map(({ title, help }) => (
                <li key={title}>
                  <strong>{title}</strong>
                  <span>{help}</span>
                </li>
              ))}
            </ul>
            <p>
              {done.unread.length
                ? `Could not look at: ${areas(done.unread)}.`
                : `Looked at ${areas()}.`}
            </p>
          </>
        )}
      </div>
    </section>
  );
}
