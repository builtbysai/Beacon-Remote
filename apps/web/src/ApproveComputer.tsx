import { useEffect, useRef, useState } from "react";
import { Character } from "./Characters.js";
import { api, ApiError } from "./api.js";

/** The question a computer asks by opening this site: may it join the signed-in account? */
export function ApproveComputer({
  code,
  onAdded,
  onClose,
}: {
  code: string;
  onAdded: (id: string) => void;
  onClose: () => void;
}) {
  const [name, setName] = useState<string | null>(null);
  const [state, setState] = useState<
    "checking" | "asking" | "adding" | "added" | "gone" | "failed"
  >("checking");
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, [state]);
  useEffect(() => {
    const controller = new AbortController();
    setState("checking");
    api<{ name: string }>(
      "device-pairing/lookup",
      { userCode: code },
      AbortSignal.any([controller.signal, AbortSignal.timeout(10_000)]),
    )
      .then((found) => {
        if (controller.signal.aborted) return;
        setName(found.name);
        setState("asking");
      })
      .catch((failure) => {
        if (controller.signal.aborted) return;
        setState(
          failure instanceof ApiError && failure.status === 404
            ? "gone"
            : "failed",
        );
      });
    return () => controller.abort();
  }, [code, attempt]);

  async function add() {
    setState("adding");
    setError("");
    try {
      const result = await api<{ machineId: string }>(
        "device-pairing/approve",
        { userCode: code },
      );
      setState("added");
      onAdded(result.machineId);
    } catch (failure) {
      if (failure instanceof ApiError && failure.status === 404)
        setState("gone");
      else {
        setState("asking");
        setError(
          failure instanceof ApiError && failure.status === 403
            ? "Your account has no room for another device. Remove one first."
            : "Couldn’t add it. Try again.",
        );
      }
    }
  }

  return (
    <section
      className="pairing-panel"
      aria-labelledby="approve-title"
      aria-busy={state === "checking" || state === "adding"}
    >
      <div className="pairing-heading">
        <h2 id="approve-title" ref={heading} tabIndex={-1}>
          {state === "added"
            ? `${name} is added`
            : state === "gone"
              ? "This request has ended"
              : name
                ? `Add ${name}?`
                : "Add this computer?"}
        </h2>
        {state !== "asking" && state !== "adding" && (
          <button className="secondary" onClick={onClose}>
            {state === "added" ? "Done" : "Close"}
          </button>
        )}
      </div>
      {state === "added" ? (
        <div role="status" className="pairing-done">
          <Character tone="mint" mood="wow" className="pairing-done-char" />
          <p>
            Go back to the Beacon Remote window on {name} to choose whether you
            can connect when nobody is there.
          </p>
        </div>
      ) : state === "gone" ? (
        <p role="status">
          In Beacon Remote on the computer, select Continue in browser to ask
          again.
        </p>
      ) : state === "failed" ? (
        <>
          <p className="error" role="alert">
            Couldn’t check the request.
          </p>
          <button onClick={() => setAttempt((value) => value + 1)}>
            Try again
          </button>
        </>
      ) : state === "checking" ? (
        <p role="status">Checking…</p>
      ) : (
        <>
          <p>
            Add it only if Beacon Remote, on the computer in front of you, shows
            this code:
          </p>
          <div className="pairing-code-row pairing-code-big">
            <code aria-label="Code on the computer">{code}</code>
          </div>
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <div className="actions approve-actions">
            <button disabled={state === "adding"} onClick={() => void add()}>
              {state === "adding" ? "Adding…" : "Add computer"}
            </button>
            <button
              className="secondary"
              disabled={state === "adding"}
              onClick={onClose}
            >
              Not now
            </button>
          </div>
        </>
      )}
    </section>
  );
}
