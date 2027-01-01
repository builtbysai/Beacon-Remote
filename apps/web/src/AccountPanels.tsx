import { WARNING_ACTIONS } from "@beacon-remote/protocol";
import { BrowserApprovals } from "./ApprovedBrowsers.js";
import { Fragment, useEffect, useState } from "react";
import { keep, readChoice } from "./tab-memory.js";
import { Empty } from "./Characters.js";
import { DataPanel } from "./DataPanel.js";
import { MfaPanel } from "./MfaPanel.js";
import { SignInSettings } from "./SignInMethods.js";
import { TeamPanel } from "./TeamPanel.js";
import { when, withoutRepeats } from "./when.js";
import { byDay, clock } from "./day-groups.js";
import { api } from "./api.js";
import { AccountIdentity } from "./AccountIdentity.js";
import { ThemeChoice, type Theme } from "./ThemePicker.js";
import { setStrictIdentity, strictIdentity } from "./peer-trust.js";

const settingsSections = [
  { id: "account", label: "Account" },
  { id: "security", label: "Security" },
  { id: "team", label: "Team" },
] as const;

type BrowserSession = {
  id: string;
  expiresAt: string;
  signedInAt: string;
  browser: string | null;
  current: boolean;
};

/** One switch that is saved as soon as it is pressed. */
function Choice({
  path,
  name,
  label,
}: {
  path: string;
  name: string;
  label: string;
}) {
  const [on, setOn] = useState<boolean | null>(null);
  const [error, setError] = useState(false);
  useEffect(() => {
    api<Record<string, boolean>>(path)
      .then((result) => setOn(result[name] === true))
      .catch(() => setError(true));
  }, [path, name]);
  async function change(next: boolean) {
    setError(false);
    setOn(next);
    try {
      await api(path, { [name]: next });
    } catch {
      setOn(!next);
      setError(true);
    }
  }
  return (
    <>
      <label>
        <input
          type="checkbox"
          checked={on ?? false}
          disabled={on === null}
          onChange={(event) => void change(event.target.checked)}
        />
        {label}
      </label>
      {error && (
        <p role="alert" className="error">
          That did not work. Please try again.
        </p>
      )}
    </>
  );
}

function NotificationChoices() {
  return (
    <div className="quiet-panel settings-strict-identity">
      <h2>Notifications</h2>
      <Choice
        path="notifications/settings"
        name="status"
        label="Tell me when a device goes offline or comes back"
      />
      <Choice
        path="account/mail"
        name="optional"
        label="Email me when a device is added or removed, or someone gets access"
      />
      <p>Security changes are always emailed.</p>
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
export const subject = (event: Activity) =>
  event.machineName ??
  (/^(account|browser|team)\./.test(event.action) ? "Your account" : "Device");
/** Being connected, whichever way: with approval there, or straight to one's own computer. */
export const isConnection = (action: string) =>
  /^(desktop|signin\.(lease|transport|wake|handoff))\./.test(action);

export function activityLabel(action: string) {
  switch (action) {
    case "account.signin.password-failed":
      return "Repeated wrong passwords for your account";
    case "account.signin.code-failed":
      return "Repeated wrong codes. Not you? Change your password";
    case "machine.enrolled":
      return "Device added";
    case "machine.boot.enabled":
      return "Availability before Windows sign-in enabled";
    case "machine.boot.disabled":
      return "Availability before Windows sign-in disabled";
    case "machine.revoked":
      return "Device removed";
    case "machine.renamed":
      return "Device renamed";
    case "desktop.left":
      return "Left the device";
    case "desktop.driver.changed":
      return "Took the mouse and keyboard";
    case "desktop.person.removed":
      return "Removed from the device";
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
    case "support.administrator.allowed":
      return "Administrator prompts allowed for a person";
    case "support.administrator.connected":
      return "A person you allowed connected as administrator";
    case "support.administrator.removed":
      return "Administrator prompts no longer allowed for a person";
    case "team.member.added":
      return "Team member added";
    case "team.member.changed":
      return "Team member changed";
    case "team.member.joined":
      return "Someone you added to your team signed in and joined";
    case "team.member.removed":
      return "Team member removed";
    case "account.exported":
      return "Account data downloaded";
    case "browser.added":
      return "New browser signed in";
    case "browser.approved":
      return "Browser approved for a device";
    case "browser.removed":
      return "Browser removed";
    case "machine.disconnected":
      return "Device disconnected";
    case "machine.restart.requested":
      return "Restart requested";
    case "machine.lock.requested":
      return "Lock requested";
    case "machine.sleep.requested":
      return "Sleep requested";
    case "machine.signout.requested":
      return "Sign out of Windows requested";
    case "machine.wake.requested":
      return "Wake requested";
    case "machine.uninstall.requested":
      return "Removal from the device requested";
    case "machine.uninstalled":
      return "Beacon Remote removed from the device";
    case "signin.authority.enabled":
      return "Access to the Windows sign-in screen turned on";
    case "signin.authority.disabled":
      return "Access to the Windows sign-in screen turned off";
    case "signin.authority.locally_disabled":
      return "Sign-in screen access turned off at the computer";
    case "signin.lease.requested":
      return "Connection opened";
    case "signin.lease.moved":
      return "Went on with it on another device";
    case "signin.lease.stopped":
      return "Connection closed";
    case "signin.transport.ended":
      return "Connection closed";
    case "windows.prompt.opened":
      return "Windows asked for permission";
    case "program.question.opened":
      return "A program asked something";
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
        />
        Only connect to devices that prove who they are
      </label>
      <p className="muted">
        Phones can’t, so they are refused. This browser only.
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
  // Where the person left these pages, for this tab: a reload opens them as they were.
  const [eventFilter, setEventFilter] = useState<string>(() =>
    readChoice(
      "activity-filter",
      ["all", "sessions", "devices", "warnings"],
      "all",
    ),
  );
  useEffect(() => keep("activity-filter", eventFilter), [eventFilter]);
  const warningsOnly = eventFilter === "warnings";
  const [section, setSection] = useState<string>(() =>
    readChoice(
      "settings-section",
      settingsSections.map((item) => item.id),
      "account",
    ),
  );
  useEffect(() => keep("settings-section", section), [section]);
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
      setNotice("Other browsers are signed out.");
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "Could not end sessions.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function endOne(id: string) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await api("account/sessions/end", { id });
      setSessions(
        (await api<{ sessions: BrowserSession[] }>("account/sessions"))
          .sessions,
      );
    } catch {
      setError("Could not sign it out. Try again.");
    } finally {
      setBusy(false);
    }
  }
  const visibleEvents = withoutRepeats(
    events ?? [],
    (event) => `${activityLabel(event.action)} ${event.machineName}`,
  ).filter(
    (event) =>
      eventFilter === "all" ||
      eventFilter === "warnings" ||
      (eventFilter === "sessions"
        ? isConnection(event.action)
        : event.machineName !== null && !isConnection(event.action)),
  );
  function exportEvents() {
    const safeCell = (value: string) => {
      const safe = /^\s*[=+\-@]/.test(value) ? `'${value}` : value;
      return `"${safe.replace(/"/g, '""')}"`;
    };
    const rows = [
      ["Event", "Action", "Device", "By", "Time"],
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
                  ["devices", "Devices"],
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
                ? "Failed sign-ins and declined connections show here."
                : events?.length
                  ? "Try a different filter."
                  : "Pairing, approvals and sessions are listed here."}
            </Empty>
          ) : (
            byDay(visibleEvents, ({ occurredAt }) => occurredAt).map(
              (group) => (
                <Fragment key={group.day}>
                  <h2 className="list-label">{group.day}</h2>
                  <ol className="activity-rows">
                    {group.items.map((event) => (
                      <li
                        key={event.id}
                        data-kind={
                          isWarning(event.action)
                            ? "warning"
                            : isConnection(event.action)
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
                          {clock(event.occurredAt)}
                        </time>
                      </li>
                    ))}
                  </ol>
                </Fragment>
              ),
            )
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
            aria-label="Account"
            hidden={section !== "account"}
          >
            <AccountIdentity />
            <div className="quiet-panel">
              <h2>Appearance</h2>
              <ThemeChoice theme={theme} onChange={onTheme} />
            </div>
            <NotificationChoices />
            <DataPanel />
          </section>
          <section
            className="settings-section"
            id="settings-security"
            aria-label="Security"
            hidden={section !== "security"}
          >
            <SignInSettings />
            <MfaPanel />
            <div className="quiet-panel browser-sessions">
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
                <p role="status">Loading…</p>
              ) : (
                <ul className="history-list">
                  {sessions?.map((session) => (
                    <li key={session.id}>
                      <strong>
                        {session.browser ??
                          (session.current
                            ? "This browser"
                            : "Another browser")}
                        {session.current && session.browser
                          ? " (this one)"
                          : ""}
                      </strong>
                      <span>Signed in {when(session.signedInAt)}</span>
                      {!session.current && (
                        <button
                          type="button"
                          className="secondary"
                          disabled={busy}
                          onClick={() => void endOne(session.id)}
                        >
                          Sign out
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              {(sessions?.filter((session) => !session.current).length ?? 0) >
                1 && (
                <button
                  className="secondary"
                  disabled={busy}
                  onClick={() => void endOthers()}
                >
                  {busy ? "Signing out…" : "Sign out all others"}
                </button>
              )}
              <StrictIdentityChoice />
            </div>
            <BrowserApprovals />
          </section>
          <section
            className="settings-section"
            id="settings-team"
            aria-label="Team access"
            hidden={section !== "team"}
          >
            <TeamPanel />
          </section>
        </div>
      </div>
    </section>
  );
}
