import { WARNING_ACTIONS } from "@beacon-remote/protocol";
import { BrowserApprovals } from "./ApprovedBrowsers.js";
import { useEffect, useState } from "react";
import { Empty } from "./Characters.js";
import { DataPanel } from "./DataPanel.js";
import { MfaPanel } from "./MfaPanel.js";
import { SignInSettings } from "./SignInMethods.js";
import { TeamPanel } from "./TeamPanel.js";
import { when } from "./when.js";
import { api } from "./api.js";
import { AccountIdentity } from "./AccountIdentity.js";
import { ThemeChoice, type Theme } from "./ThemePicker.js";
import { setStrictIdentity, strictIdentity } from "./peer-trust.js";

const settingsSections = [
  { id: "account", label: "Account" },
  { id: "appearance", label: "Appearance" },
  { id: "team", label: "Team" },
  { id: "data", label: "Data" },
] as const;

type BrowserSession = {
  expiresAt: string;
  signedInAt: string;
  browser: string | null;
  current: boolean;
};

function MailChoice() {
  const [optional, setOptional] = useState<boolean | null>(null);
  const [error, setError] = useState(false);
  useEffect(() => {
    api<{ optional: boolean }>("account/mail")
      .then((result) => setOptional(result.optional))
      .catch(() => setError(true));
  }, []);
  async function change(next: boolean) {
    setError(false);
    setOptional(next);
    try {
      await api("account/mail", { optional: next });
    } catch {
      setOptional(!next);
      setError(true);
    }
  }
  return (
    <div className="quiet-panel settings-strict-identity">
      <h2>Emails</h2>
      <p>
        Changes to how you sign in are always emailed to you. Reset and sign-in
        links are sent when asked for.
      </p>
      <label>
        <input
          type="checkbox"
          checked={optional ?? true}
          disabled={optional === null}
          onChange={(event) => void change(event.target.checked)}
        />{" "}
        Also email me when a computer is added or removed, or someone is given
        access
      </label>
      {error && (
        <p role="alert" className="error">
          That did not work. Please try again.
        </p>
      )}
    </div>
  );
}

export type Activity = {
  id: string;
  action: string;
  occurredAt: string;
  machineName: string | null;
  // Who did it, when it was a helper or team member rather than this account.
  actor?: string | null;
};

export const isWarning = (action: string) => WARNING_ACTIONS.includes(action);
/** What a row is about when it is not a computer. */
const subject = (event: Activity) =>
  event.machineName ??
  (event.action.startsWith("account.") ? "Your account" : "Computer");

export function activityLabel(action: string) {
  switch (action) {
    case "account.signin.password-failed":
      return "Repeated wrong passwords for your account";
    case "account.signin.code-failed":
      return "Repeated wrong sign-in codes. If this was not you, change your password";
    case "machine.enrolled":
      return "Computer paired";
    case "machine.boot.enabled":
      return "Availability before Windows sign-in enabled";
    case "machine.boot.disabled":
      return "Availability before Windows sign-in disabled";
    case "machine.revoked":
      return "Access revoked";
    case "machine.renamed":
      return "Computer renamed";
    case "desktop.left":
      return "Left the computer";
    case "desktop.driver.changed":
      return "Took the mouse and keyboard";
    case "desktop.person.removed":
      return "Removed from the computer";
    case "desktop.view.accepted":
      return "Viewing approved";
    case "desktop.control.accepted":
      return "Control approved";
    case "desktop.control.denied":
      return "Control declined";
    case "desktop.control.requested:desktop":
      return "Control requested";
    case "desktop.control.interrupted:backend-restart":
      return "Control interrupted";
    case "desktop.view.denied":
      return "Viewing declined";
    case "desktop.view.interrupted:backend-restart":
      return "Viewing interrupted";
    case "desktop.view.requested:desktop":
      return "Viewing requested";
    case "desktop.view.requested:synthetic":
      return "Video test requested";
    case "machine.access.attended":
      return "Approval required again";
    case "machine.access.trusted-view":
      return "Trusted viewing turned on";
    case "machine.access.trusted-control":
      return "Trusted control turned on";
    case "machine.access.control-off":
      return "Trusted control turned off";
    case "machine.idle.off":
      return "Connection stays open when not used";
    case "machine.idle.5":
      return "Connection ends after 5 minutes without use";
    case "machine.idle.15":
      return "Connection ends after 15 minutes without use";
    case "machine.idle.30":
      return "Connection ends after 30 minutes without use";
    case "machine.idle.60":
      return "Connection ends after 1 hour without use";
    case "machine.helpers.off":
      return "Helpers need approval again";
    case "machine.helpers.view":
      return "Remembered helpers may view without asking";
    case "machine.helpers.control":
      return "Remembered helpers may control without asking";
    case "support.invitation.created:view":
      return "Support code created (view)";
    case "support.invitation.created:control":
      return "Support code created (control)";
    case "support.invitation.claimed:view":
      return "Support code used (view)";
    case "support.invitation.claimed:control":
      return "Support code used (control)";
    case "support.relationship.granted:view":
      return "Support access given (view)";
    case "support.relationship.granted:control":
      return "Support access given (control)";
    case "support.relationship.revoked":
      return "Support access removed";
    case "team.member.added":
      return "Team member added";
    case "team.member.changed":
      return "Team member changed";
    case "team.member.removed":
      return "Team member removed";
    case "account.exported":
      return "Account data downloaded";
    case "browser.added":
      return "New browser signed in";
    case "browser.approved":
      return "Browser approved for a computer";
    case "browser.removed":
      return "Browser removed";
    case "machine.disconnected":
      return "Computer disconnected";
    case "machine.restart.requested":
      return "Restart requested";
    case "machine.wake.requested":
      return "Wake requested";
    case "machine.uninstall.requested":
      return "Removal from the computer requested";
    case "machine.uninstalled":
      return "Beacon Remote removed from the computer";
    case "signin.authority.enabled":
      return "Access to the Windows sign-in screen turned on";
    case "signin.authority.disabled":
      return "Access to the Windows sign-in screen turned off";
    case "signin.authority.locally_disabled":
      return "Sign-in screen access turned off at the computer";
    case "signin.lease.requested":
      return "Connection opened";
    case "signin.lease.stopped":
      return "Connection closed";
    case "signin.transport.ended":
      return "Connection closed";
    case "signin.wake.requested":
      return "Password prompt brought up";
    case "signin.handoff.ready":
    case "signin.handoff.connected":
      return "Continued to the desktop after sign-in";
    case "support.handoff":
      return "Support session handed over";
    case "support.link.claimed":
      return "Support link used";
    default:
      return readableAction(action);
  }
}

/** An event this page does not know yet reads as words, never as an internal identifier. */
export function readableAction(action: string) {
  const words = action
    .split(/[.:_-]+/)
    .filter(Boolean)
    .join(" ")
    .trim();
  return words ? words[0]!.toUpperCase() + words.slice(1) : "Activity";
}

function StrictIdentityChoice() {
  const [on, setOn] = useState(() => strictIdentity());
  const [kept, setKept] = useState(true);
  return (
    <div className="settings-strict-identity">
      <label>
        <input
          type="checkbox"
          checked={on}
          onChange={(event) => {
            const next = event.currentTarget.checked;
            setKept(setStrictIdentity(next));
            setOn(next);
          }}
        />{" "}
        Only connect to computers that prove who they are
      </label>
      <p className="muted">
        Unattended access to a Windows computer always requires this proof, on
        or off. Turn this on to also refuse computers that send no proof when
        someone there approves the connection, and phones. A wrong proof is
        always refused, and a changed key always asks you first. Applies to this
        browser only.
      </p>
      {!kept && (
        <p role="status" className="notice">
          This browser would not keep the choice.
        </p>
      )}
    </div>
  );
}

export function AccountPanels({
  activity,
  theme,
  onTheme,
}: {
  activity: boolean;
  theme: Theme;
  onTheme: (theme: Theme) => void;
}) {
  const [sessions, setSessions] = useState<BrowserSession[] | null>(null);
  const [events, setEvents] = useState<Activity[] | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [loading, setLoading] = useState(true);
  const [eventFilter, setEventFilter] = useState("all");
  const warningsOnly = eventFilter === "warnings";
  const [section, setSection] = useState<string>("account");
  useEffect(() => {
    let disposed = false;
    setError("");
    setNotice("");
    setSessions(null);
    setEvents(null);
    setLoading(true);
    if (activity)
      void api<{ events: Activity[] }>(
        warningsOnly ? "activity?warnings=1" : "activity",
      )
        .then((data) => {
          if (!disposed) setEvents(data.events);
        })
        .catch((failure) => {
          if (!disposed)
            setError(
              failure instanceof Error
                ? failure.message
                : "Could not load activity.",
            );
        })
        .finally(() => {
          if (!disposed) setLoading(false);
        });
    else
      void api<{ sessions: BrowserSession[] }>("account/sessions")
        .then((data) => {
          if (!disposed) setSessions(data.sessions);
        })
        .catch((failure) => {
          if (!disposed)
            setError(
              failure instanceof Error
                ? failure.message
                : "Could not load browser sessions.",
            );
        })
        .finally(() => {
          if (!disposed) setLoading(false);
        });
    return () => {
      disposed = true;
    };
  }, [activity, refresh, warningsOnly]);
  async function endOthers() {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await api("account/sessions/end-others", {});
      const result = await api<{ sessions: BrowserSession[] }>(
        "account/sessions",
      );
      setSessions(result.sessions);
      setNotice("Other browser sessions ended.");
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "Could not end sessions.",
      );
    } finally {
      setBusy(false);
    }
  }
  const visibleEvents = (events ?? []).filter(
    (event) =>
      eventFilter === "all" ||
      eventFilter === "warnings" ||
      (eventFilter === "sessions"
        ? event.action.startsWith("desktop.")
        : event.action.startsWith("machine.")),
  );
  function exportEvents() {
    const safeCell = (value: string) => {
      const safe = /^\s*[=+\-@]/.test(value) ? `'${value}` : value;
      return `"${safe.replace(/"/g, '""')}"`;
    };
    const rows = [
      ["Event", "Action", "Computer", "By", "Time"],
      ...visibleEvents.map((event) => [
        activityLabel(event.action),
        event.action,
        subject(event),
        event.actor ?? "",
        event.occurredAt,
      ]),
    ];
    const file = new Blob(
      [rows.map((row) => row.map(safeCell).join(",")).join("\r\n")],
      {
        type: "text/csv;charset=utf-8",
      },
    );
    const url = URL.createObjectURL(file);
    const link = document.createElement("a");
    link.href = url;
    link.download = "beacon-remote-activity.csv";
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 5000);
  }
  if (activity)
    return (
      <section className="workspace-page activity-page">
        <div className="workspace-page-heading">
          <h1>Activity</h1>
          <div className="activity-heading-actions">
            <button
              className="secondary"
              disabled={loading}
              onClick={() => setRefresh((value) => value + 1)}
            >
              {loading ? "Refreshing…" : "Refresh"}
            </button>
            <button
              className="secondary"
              disabled={!visibleEvents.length}
              onClick={exportEvents}
            >
              Export
            </button>
          </div>
        </div>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <div className="workspace-panel activity-workspace">
          <div className="activity-tools">
            <div className="filter-chips" role="group" aria-label="Show">
              {(
                [
                  ["all", "All"],
                  ["sessions", "Sessions"],
                  ["devices", "Computers"],
                  ["warnings", "Warnings"],
                ] as const
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  className="chip"
                  aria-pressed={eventFilter === id}
                  onClick={() => setEventFilter(id)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          {loading && events === null ? (
            <p className="workspace-panel-empty" role="status">
              Loading activity…
            </p>
          ) : error && events === null ? (
            <p className="workspace-panel-empty">Unable to load activity.</p>
          ) : visibleEvents.length === 0 ? (
            <Empty
              title={
                warningsOnly
                  ? "No warnings"
                  : events?.length
                    ? "Nothing matches"
                    : "No activity yet"
              }
              tone="mint"
            >
              {warningsOnly
                ? "Repeated failed sign-ins and declined connections are listed here."
                : events?.length
                  ? "Try a different filter."
                  : "Pairing, approvals and sessions are listed here."}
            </Empty>
          ) : (
            <ol className="activity-rows">
              {visibleEvents.map((event) => (
                <li
                  key={event.id}
                  data-kind={
                    isWarning(event.action)
                      ? "warning"
                      : event.action.startsWith("desktop.")
                        ? "session"
                        : "device"
                  }
                >
                  <strong>{activityLabel(event.action)}</strong>
                  <span>
                    {subject(event)}
                    {event.actor ? ` · by ${event.actor}` : ""}
                  </span>
                  <time
                    dateTime={event.occurredAt}
                    title={new Date(event.occurredAt).toLocaleString()}
                  >
                    {when(event.occurredAt)}
                  </time>
                </li>
              ))}
            </ol>
          )}
        </div>
      </section>
    );
  return (
    <section className="workspace-page settings-page">
      <div className="workspace-page-heading">
        <h1>Settings</h1>
      </div>
      <div className="settings-layout">
        <nav className="settings-nav" aria-label="Settings sections">
          {settingsSections.map((item) => (
            <button
              key={item.id}
              type="button"
              aria-current={section === item.id ? "page" : undefined}
              aria-controls={`settings-${item.id}`}
              onClick={() => setSection(item.id)}
            >
              {item.label}
            </button>
          ))}
        </nav>
        <div className="settings-content">
          <section
            className="settings-section"
            id="settings-account"
            aria-label="Account and security"
            hidden={section !== "account"}
          >
            <AccountIdentity />
            <SignInSettings />
            <div id="settings-security">
              <BrowserApprovals />
              <MfaPanel />
              <div className="quiet-panel">
                <div className="settings-section-heading">
                  <h2>Signed-in browsers</h2>
                  <button
                    className="secondary"
                    disabled={loading || busy}
                    onClick={() => setRefresh((value) => value + 1)}
                  >
                    {loading ? "Refreshing…" : "Refresh"}
                  </button>
                </div>
                {error && (
                  <p role="alert" className="error">
                    {error}
                  </p>
                )}
                {notice && (
                  <p role="status" className="notice">
                    {notice}
                  </p>
                )}
                {sessions === null && !error ? (
                  <p role="status">Loading browser sessions…</p>
                ) : (
                  <ul className="history-list">
                    {sessions?.map((session, index) => (
                      <li key={`${session.expiresAt}-${index}`}>
                        <strong>
                          {session.browser ??
                            (session.current
                              ? "This browser"
                              : "Another browser")}
                          {session.current && session.browser
                            ? " (this one)"
                            : ""}
                        </strong>
                        <span>
                          Signed in {when(session.signedInAt)}, until{" "}
                          {when(session.expiresAt)}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
                <button
                  disabled={
                    busy || !sessions?.some((session) => !session.current)
                  }
                  onClick={() => {
                    void endOthers();
                  }}
                >
                  {busy ? "Ending sessions…" : "End other browser sessions"}
                </button>
                <StrictIdentityChoice />
              </div>
              <MailChoice />
            </div>
          </section>
          <section
            className="settings-section"
            id="settings-appearance"
            aria-label="Appearance"
            hidden={section !== "appearance"}
          >
            <div className="quiet-panel">
              <div className="settings-section-heading">
                <h2>Appearance</h2>
              </div>
              <p>
                Light or dark can also be switched from the button in the
                header. System follows your device and changes with it.
              </p>
              <ThemeChoice theme={theme} onChange={onTheme} />
            </div>
          </section>
          <section
            className="settings-section"
            id="settings-team"
            aria-label="Team access"
            hidden={section !== "team"}
          >
            <TeamPanel />
          </section>
          <section
            className="settings-section"
            id="settings-data"
            aria-label="Data and deletion"
            hidden={section !== "data"}
          >
            <DataPanel />
          </section>
        </div>
      </div>
    </section>
  );
}
