import { useCallback, useEffect, useRef, useState } from "react";
import { api, ApiError } from "./api.js";
import {
  driverLine,
  ownConnection,
  steps,
  type People,
  type Step,
} from "./session-people.js";

// Everyone on this computer, who has the mouse and keyboard, and moving it between them (ADR 0076). Quiet while only
// one person is connected.
export function SessionPeople({
  machineId,
  connection,
  own = false,
  onDriving,
}: {
  machineId?: string;
  connection?: string;
  own?: boolean;
  /** Whether this page's mouse and keyboard count now. */
  onDriving?: (driving: boolean) => void;
}) {
  const [view, setView] = useState<People | null>(null);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const live = useRef(true);
  const load = useCallback(async () => {
    if (!machineId) return;
    try {
      const next = await api<People>(`machines/${machineId}/people`);
      if (live.current) setView(next);
    } catch {
      // The next look tries again; the connection itself has its own notices.
    }
  }, [machineId]);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  // Often enough for a request to be noticed while there is company, seldom while there is none.
  const company = (view?.people.length ?? 0) > 1;
  useEffect(() => {
    void load();
    const timer = setInterval(
      () => {
        if (!document.hidden) void load();
      },
      company ? 3000 : 10_000,
    );
    return () => clearInterval(timer);
  }, [load, company]);
  const mine =
    view && (own ? ownConnection(view) : ownConnection(view, connection));
  const driving = mine?.driving ?? true;
  useEffect(() => onDriving?.(driving), [driving, onDriving]);
  if (!view || !company) return null;
  const asking = view.people.find(
    (person) =>
      person.asking &&
      person.id !== mine?.id &&
      (view.mayManage || mine?.driving),
  );
  async function act(step: Step) {
    setBusy(true);
    setError("");
    try {
      await api(`machines/${machineId}/${step.path}`, { person: step.person });
      await load();
    } catch (failure) {
      setError(
        failure instanceof ApiError ? failure.message : "That did not work.",
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="session-people">
      <button
        type="button"
        className="viewer-menu"
        aria-expanded={open}
        title={driverLine(view.people, mine ?? undefined)}
        onClick={() => setOpen((value) => !value)}
      >
        {view.people.length} people
      </button>
      {asking && !open && (
        <div className="session-people-list" role="alert">
          <p>{asking.name} asks for the mouse and keyboard</p>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void act({ label: "", path: "driver", person: asking.id })
            }
          >
            Give control
          </button>
          {error && <p role="alert">{error}</p>}
        </div>
      )}
      {open && (
        <div
          className="session-people-list"
          role="region"
          aria-label="People connected"
        >
          <p role="status">{driverLine(view.people, mine ?? undefined)}</p>
          <ul>
            {view.people.map((person) => (
              <li key={person.id}>
                <span>
                  <strong>
                    {person.id === mine?.id ? "You" : person.name}
                  </strong>
                  <small>
                    {[
                      person.owner && "Owner",
                      person.driving
                        ? "In control"
                        : person.mayControl
                          ? "Watching"
                          : "May only watch",
                      person.asking && "Asks for control",
                      !person.connected && "Connecting",
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </small>
                </span>
                {steps(view, person, mine ?? undefined).map((step) => (
                  <button
                    type="button"
                    key={step.path}
                    disabled={
                      busy || (step.path === "driver/ask" && person.asking)
                    }
                    onClick={() => void act(step)}
                  >
                    {step.label}
                  </button>
                ))}
              </li>
            ))}
          </ul>
          {error && <p role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}
