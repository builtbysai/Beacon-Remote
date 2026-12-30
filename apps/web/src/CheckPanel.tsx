import { useEffect, useState } from "react";
import {
  areas,
  type CheckClient,
  type CheckState,
  type Fix,
} from "./check-client.js";
import { Dialog } from "./Dialog.js";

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
  const [asking, setAsking] = useState<Fix | null>(null);
  const [result, setResult] = useState("");
  useEffect(() => {
    if (!client) return setState("opening");
    client.state = setState;
    client.result = setResult;
    return () => {
      client.state = () => {};
      client.result = () => {};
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
              : state === "fixing"
                ? "One moment…"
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
            setResult("");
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
        {result && (
          <p role="status" className="check-result">
            {result}
          </p>
        )}
        {done && (
          <>
            <ul>
              {done.findings.map(({ title, help, fixes }) => (
                <li key={title}>
                  <strong>{title}</strong>
                  <span>{help}</span>
                  {fixes?.length ? (
                    <div>
                      {fixes.map((fix) => (
                        <button
                          type="button"
                          className="secondary"
                          key={fix.fix}
                          onClick={() => setAsking(fix)}
                        >
                          {fix.label}
                        </button>
                      ))}
                    </div>
                  ) : null}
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
      {asking && (
        <Dialog
          title={asking.question}
          titleId="check-fix-title"
          onClose={() => setAsking(null)}
        >
          <p>{asking.warning}</p>
          <button
            type="button"
            onClick={() => {
              setResult("");
              client?.fix(asking);
              setAsking(null);
            }}
          >
            {asking.label}
          </button>
        </Dialog>
      )}
    </section>
  );
}
