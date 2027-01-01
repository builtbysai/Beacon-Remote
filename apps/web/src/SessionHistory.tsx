import { Fragment, useEffect, useState } from "react";
import { Empty } from "./Characters.js";
import { api } from "./api.js";
import { byDay, clock, lasted } from "./day-groups.js";

export type SessionRecord = {
  id: string;
  machineName: string;
  machineId?: string;
  phone?: boolean;
  endedAt?: string | null;
  // The usual connection to a computer of one's own, without asking there.
  direct?: boolean;
  source: "desktop" | "synthetic";
  capability?: "desktop:view" | "desktop:control";
  status: string;
  createdAt: string;
  expiresAt: string | null;
  // Set when someone else (a support helper) ran this session on your computer.
  controller?: string | null;
  // Measured by the viewer while the session ran; absent when nothing was sampled.
  quality?: {
    samples: number;
    route: string;
    height: number | null;
    fps: number | null;
    rttMs: number | null;
    rttP95Ms: number | null;
    lossPct: number | null;
  } | null;
};

export function qualityLine(
  quality: SessionRecord["quality"],
  phone = false,
): string {
  if (!quality) return "—";
  return [
    quality.route,
    // A phone is held upright: its height would read as a far sharper picture than it is.
    quality.height && !phone ? `${quality.height}p` : null,
    quality.fps ? `${quality.fps} fps` : null,
    quality.rttMs === null ? null : `${quality.rttMs} ms`,
    quality.lossPct && quality.lossPct >= 0.5
      ? `${quality.lossPct}% loss`
      : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/**
 * What a person can do about a poor connection, from the numbers measured during the session. Null when it was fine,
 * or when there is nothing measured to judge. One sentence, most useful first; it never blames a side it cannot know.
 */
export function diagnosis(quality: SessionRecord["quality"]): string | null {
  if (!quality || quality.samples < 3 || quality.route === "Unavailable")
    return null;
  if (quality.lossPct !== null && quality.lossPct >= 2)
    return "Weak network. Try a cable or stronger Wi-Fi.";
  const slow = quality.rttP95Ms ?? quality.rttMs;
  if (slow !== null && slow >= 250)
    return quality.route === "Relayed"
      ? "Slow relay route. Try another network."
      : "Slow network. Try another one.";
  if (quality.fps !== null && quality.fps > 0 && quality.fps < 10)
    return "If motion stutters, lower the picture quality.";
  return null;
}

export function sessionState(status: string) {
  switch (status) {
    case "requested":
      return "Waiting for approval";
    case "connecting":
      return "Connecting";
    case "active":
      return "Active";
    case "denied":
      return "Declined";
    case "expired":
      return "Expired";
    case "ended":
      return "Ended";
    default:
      return status;
  }
}

export function SessionHistory() {
  const [data, setData] = useState<{
    available: boolean;
    sessions: SessionRecord[];
  } | null>(null);
  const [error, setError] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [loading, setLoading] = useState(true);
  const [stopping, setStopping] = useState<string | null>(null);
  useEffect(() => {
    let disposed = false;
    setError("");
    setLoading(true);
    void api<{ available: boolean; sessions: SessionRecord[] }>("sessions")
      .then((result) => {
        if (!disposed) setData(result);
      })
      .catch((failure) => {
        if (!disposed)
          setError(
            failure instanceof Error
              ? failure.message
              : "Could not load sessions.",
          );
      })
      .finally(() => {
        if (!disposed) setLoading(false);
      });
    return () => {
      disposed = true;
    };
  }, [refresh]);

  const active =
    data?.sessions.filter((session) =>
      ["requested", "connecting", "active"].includes(session.status),
    ) ?? [];
  // A session can end elsewhere. While one is still open here, look again every 10 seconds the page is visible, and
  // whenever the page comes back into view; settled history needs no polling.
  const open = active.length > 0;
  useEffect(() => {
    const again = () => {
      if (document.visibilityState === "visible")
        setRefresh((value) => value + 1);
    };
    document.addEventListener("visibilitychange", again);
    const timer = open ? setInterval(again, 10_000) : undefined;
    return () => {
      document.removeEventListener("visibilitychange", again);
      if (timer) clearInterval(timer);
    };
  }, [open]);
  const recent =
    data?.sessions.filter(
      (session) =>
        !["requested", "connecting", "active"].includes(session.status),
    ) ?? [];

  async function stopSession({ id, direct, machineId }: SessionRecord) {
    setStopping(id);
    setError("");
    try {
      await api(
        direct ? `machines/${machineId}/disconnect` : `sessions/${id}/stop`,
        {},
      );
      setRefresh((value) => value + 1);
    } catch {
      setError("Could not stop it. Try again.");
    } finally {
      setStopping(null);
    }
  }

  return (
    <section className="workspace-page sessions-page">
      <div className="workspace-page-heading">
        <h1>Sessions</h1>
        <button
          className="secondary"
          disabled={loading}
          onClick={() => setRefresh((value) => value + 1)}
        >
          {loading ? "Refreshing…" : "Refresh"}
        </button>
      </div>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {loading && !data ? (
        <p className="note" role="status">
          Loading sessions…
        </p>
      ) : error && !data ? (
        <p className="note">Unable to load sessions.</p>
      ) : data && !data.available ? (
        <p className="note">Sessions are off on this server.</p>
      ) : (
        <>
          {active.length > 0 && (
            <section className="workspace-panel" aria-label="Active sessions">
              <ul className="session-rows">
                {active.map((session) => (
                  <li key={session.id}>
                    <span
                      className={`status-dot ${session.status === "active" ? "online" : "waiting"}`}
                      aria-hidden="true"
                    />
                    <div>
                      <strong>{session.machineName}</strong>
                      {session.controller && <span>{session.controller}</span>}
                      <span>
                        {sessionState(session.status)} ·{" "}
                        {session.source === "desktop"
                          ? session.capability === "desktop:control"
                            ? "Mouse and keyboard"
                            : "View only"
                          : "Video test"}
                        {session.expiresAt === null && !session.direct
                          ? session.status === "active"
                            ? " · Until stopped"
                            : " · Approval expires after two minutes"
                          : ""}
                      </span>
                    </div>
                    <button
                      className="secondary"
                      disabled={stopping === session.id}
                      onClick={() => void stopSession(session)}
                    >
                      {stopping === session.id ? "Stopping…" : "Stop"}
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          )}
          {recent.length === 0 && active.length === 0 ? (
            <Empty title="No sessions yet" tone="sun">
              Connect to a device and it shows up here.
            </Empty>
          ) : (
            recent.length > 0 && (
              <section className="session-recent" aria-label="Recent sessions">
                {byDay(recent, ({ createdAt }) => createdAt).map((group) => (
                  <Fragment key={group.day}>
                    <h2 className="list-label">{group.day}</h2>
                    <ol className="session-rows session-cards">
                      {group.items.map((session) => (
                        <li key={session.id} data-result={session.status}>
                          <svg
                            className="session-icon"
                            viewBox="0 0 24 24"
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="1.8"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                            aria-hidden="true"
                          >
                            {session.capability === "desktop:control" ? (
                              <path d="m6 3 12 8-5.5 1.5L10 18 6 3Z" />
                            ) : (
                              <>
                                <path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z" />
                                <circle cx="12" cy="12" r="2.8" />
                              </>
                            )}
                          </svg>
                          <div>
                            <strong>{session.machineName}</strong>
                            {session.controller && (
                              <span>{session.controller}</span>
                            )}
                            <span>
                              {session.source === "desktop"
                                ? session.capability === "desktop:control"
                                  ? "Control"
                                  : "View only"
                                : "Video test"}
                              {[
                                "",
                                session.status === "ended"
                                  ? lasted(session.createdAt, session.endedAt)
                                  : sessionState(session.status),
                                session.quality &&
                                  qualityLine(session.quality, session.phone),
                              ]
                                .filter(
                                  (part) => part !== null && part !== undefined,
                                )
                                .join(" · ")}
                            </span>
                            {diagnosis(session.quality) && (
                              <small className="session-hint">
                                {diagnosis(session.quality)}
                              </small>
                            )}
                          </div>
                          <time
                            dateTime={session.createdAt}
                            title={new Date(session.createdAt).toLocaleString()}
                          >
                            {clock(session.createdAt)}
                          </time>
                        </li>
                      ))}
                    </ol>
                  </Fragment>
                ))}
              </section>
            )
          )}
        </>
      )}
    </section>
  );
}
