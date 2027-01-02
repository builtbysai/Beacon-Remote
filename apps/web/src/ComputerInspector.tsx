import { when, withoutRepeats } from "./when.js";
import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  opensWithAllDisplays,
  saveViewPreferences,
} from "./view-preferences.js";
import { useMediaQuery, useModalSheet } from "./modal-sheet.js";
import {
  ALL_DISPLAYS,
  canShowAllDisplays,
  fromBase64url,
  IDLE_MINUTES,
  keyFingerprint,
  type Machine,
} from "@beacon-remote/protocol";
import { AccessChoice } from "./AccessChoice.js";
import { lasted } from "./day-groups.js";
import { parseTags } from "./address-book.js";
import { api } from "./api.js";
import { activityLabel, type Activity } from "./AccountPanels.js";
import { sessionState, type SessionRecord } from "./SessionHistory.js";
import { WorkspaceIcon } from "./WorkspaceIcon.js";
import { PhoneAlerts } from "./PhoneAlerts.js";
import { SupportAccess } from "./SupportAccess.js";
import { DeviceActions } from "./DeviceActions.js";
import { DeviceShortcut, shortcutForDevice } from "./DeviceShortcut.js";
import { Health } from "./Health.js";
import { PowerActions } from "./PowerActions.js";
import { SignInAccess } from "./SignInAccess.js";
import { NeighbourLook } from "./NeighbourLook.js";
import { Character, toneFor } from "./Characters.js";
import { hostReturning } from "./computer-status.js";
import { changeLabel, type Timeline, whyGone } from "./timeline.js";
import { whyAway } from "./trouble.js";
import { useSheet, useSlidingPill, useSmoothHeight } from "./motion.js";

const TABS = [
  ["overview", "Overview"],
  ["sharing", "Sharing"],
  ["history", "History"],
  ["more", "More"],
] as const;

// The short code of the computer's identity key (ADR 0061), to compare with the one in its own window.
function IdentityKeyRow({
  identityKey,
  removed,
  replacement,
}: {
  identityKey: string | undefined;
  removed: boolean;
  replacement: boolean;
}) {
  const [code, setCode] = useState("");
  useEffect(() => {
    const key = identityKey ? fromBase64url(identityKey) : null;
    if (!key || key.length !== 32) {
      setCode("");
      return;
    }
    let live = true;
    void keyFingerprint(key).then((value) => {
      if (live) setCode(value);
    });
    return () => {
      live = false;
    };
  }, [identityKey]);
  if (!code) return null;
  return (
    <>
      <div
        className="inspector-id"
        title="Should match the code in Beacon Remote on the device"
      >
        <span>Identity key</span>
        <code>{code}</code>
      </div>
      {replacement && !removed && (
        <p className="inspector-note">
          Added again, so its key code is new. It should match the one on the
          computer.
        </p>
      )}
      {removed && (
        <p className="inspector-note">
          Removed. Adding it again gives it a new key code.
        </p>
      )}
    </>
  );
}

export function ComputerInspector({
  machine,
  onClose,
  onUpdated,
  onRevoke,
  stale,
  onRequestView,
  onRequestControl,
  onRequestOnly,
  onWake,
  waking = false,
  viewEnabled = false,
  controlEnabled = false,
  requesting = false,
  sessionActive = false,
  onRestart,
  onClear,
  onRequestSignIn,
  replacesRemoved = false,
}: {
  machine: Machine;
  onClose: () => void;
  onUpdated: () => Promise<void>;
  onRevoke: () => Promise<void>;
  stale: boolean;
  onRequestView?: (displayId?: string) => void;
  onRequestControl?: (displayId?: string) => void;
  /** Connects with only a terminal or only the files, without the picture. */
  onRequestOnly?: (what: "terminal" | "files" | "check") => void;
  /** Wakes it and then connects; given only when something can wake it. */
  onWake?: () => void;
  waking?: boolean;
  viewEnabled?: boolean;
  controlEnabled?: boolean;
  requesting?: boolean;
  sessionActive?: boolean;
  onRestart?: (previousInstance: string | null) => void;
  onClear: () => void;
  onRequestSignIn?: () => void;
  /** Whether a removed computer has this one's name (see computer-replacement.ts). */
  replacesRemoved?: boolean;
}) {
  const displays = machine.displays ?? [];
  const canShowAll = canShowAllDisplays(displays);
  const [display, setDisplay] = useState(() =>
    opensWithAllDisplays(machine) ? ALL_DISPLAYS : "",
  );
  // Only a display this computer reported can be chosen; otherwise the primary display is shared.
  const displayId =
    displays.some((entry) => entry.id === display && !entry.primary) ||
    (display === ALL_DISPLAYS && canShowAll)
      ? display
      : undefined;
  const [editing, setEditing] = useState(false);
  const closeButton = useRef<HTMLButtonElement>(null);
  const editButton = useRef<HTMLButtonElement>(null);
  const wasEditing = useRef(false);
  useEffect(() => {
    closeButton.current?.focus();
  }, []);
  useEffect(() => {
    if (!editing && wasEditing.current) editButton.current?.focus();
    wasEditing.current = editing;
  }, [editing]);
  const [name, setName] = useState(machine.name);
  const [group, setGroup] = useState(machine.group ?? "");
  const [tags, setTags] = useState((machine.tags ?? []).join(", "));
  const [note, setNote] = useState(machine.note ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<"overview" | "sharing" | "history" | "more">(
    "overview",
  );
  // Stays once it was there, so lowering it does not make it vanish.
  const [helpersShown] = useState(machine.helpersUnattended !== "off");
  const historyOpen = tab === "history";
  // The way the next details come from: +1 from the right, -1 from the left.
  const [way, setWay] = useState(1);
  const choose = (next: (typeof TABS)[number][0]) => {
    const at = (id: string) => TABS.findIndex(([one]) => one === id);
    setWay(at(next) < at(tab) ? -1 : 1);
    setTab(next);
  };
  const tabRow = useRef<HTMLDivElement>(null);
  useSlidingPill(tabRow, tab);
  const panels = useRef<HTMLDivElement>(null);
  useSmoothHeight(panels);
  const swipe = useRef<{ x: number; y: number } | null>(null);
  const [copied, setCopied] = useState(false);
  const [shortcutOpen, setShortcutOpen] = useState(false);
  const [historyRefresh, setHistoryRefresh] = useState(0);
  const [history, setHistory] = useState<{
    events: Activity[];
    sessions: SessionRecord[];
    sessionsAvailable: boolean;
  } | null>(null);
  const [historyError, setHistoryError] = useState("");
  const [historyLoading, setHistoryLoading] = useState(false);
  const [timeline, setTimeline] = useState<Timeline | null>(null);
  // Again whenever its state changes, and when the history is opened or refreshed.
  useEffect(() => {
    if (machine.phone || machine.revokedAt) return;
    let disposed = false;
    api<Timeline>(`machines/${machine.id}/timeline`)
      .then((found) => {
        if (!disposed) setTimeline(found);
      })
      .catch(() => {
        // The plain advice stays.
        if (!disposed) setTimeline(null);
      });
    return () => {
      disposed = true;
    };
  }, [
    machine.id,
    machine.phone,
    machine.revokedAt,
    machine.online,
    machine.bootState,
    historyOpen,
    historyRefresh,
  ]);
  const gone = stale ? "" : whyGone(machine, timeline);
  const unavailable =
    stale && !machine.revokedAt
      ? "Status unavailable. Refresh before connecting."
      : !machine.online || machine.revokedAt
        ? whyAway(machine)
        : sessionActive
          ? "End the current session first."
          : !viewEnabled
            ? "Desktop access is off on this server."
            : "";
  const cannotConnect = Boolean(unavailable) || requesting || busy;
  const trusted = machine.accessMode === "trusted";
  // Trusted access is switched on at the computer; from here it can only be switched off.
  async function lower(
    body:
      | { mode: "attended" }
      | { allowControl: false }
      | { helpers: "off" | "view" },
  ) {
    setBusy(true);
    setError("");
    try {
      await api(`machines/${machine.id}/access`, body);
      await onUpdated();
    } catch {
      setError("Could not change access.");
    } finally {
      setBusy(false);
    }
  }
  async function endWhenIdle(minutes: number | null) {
    setBusy(true);
    setError("");
    try {
      await api(`machines/${machine.id}/idle`, { minutes });
      await onUpdated();
    } catch {
      setError("Could not change when unused connections end.");
    } finally {
      setBusy(false);
    }
  }
  async function setting(
    path: "terminal-finish" | "stay-reachable" | "terminal/stop",
    body: object,
    failed: string,
  ) {
    setBusy(true);
    setError("");
    try {
      await api(`machines/${machine.id}/${path}`, body);
      await onUpdated();
    } catch {
      setError(failed);
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => {
    if (!historyOpen) return;
    let disposed = false;
    setHistory(null);
    setHistoryLoading(true);
    setHistoryError("");
    const filter = `machineId=${encodeURIComponent(machine.id)}`;
    void Promise.all([
      api<{ events: Activity[] }>(`activity?${filter}`),
      api<{ available: boolean; sessions: SessionRecord[] }>(
        `sessions?${filter}`,
      ),
    ])
      .then(([activity, sessions]) => {
        if (!disposed)
          setHistory({
            events: activity.events,
            sessions: sessions.sessions,
            sessionsAvailable: sessions.available,
          });
      })
      .catch(() => {
        if (!disposed) setHistoryError("Could not load history.");
      })
      .finally(() => {
        if (!disposed) setHistoryLoading(false);
      });
    return () => {
      disposed = true;
    };
  }, [historyOpen, historyRefresh, machine.id, machine.revokedAt]);
  async function rename(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setBusy(true);
    setError("");
    const chosen = parseTags(tags);
    if (chosen.length > 10 || chosen.some((tag) => tag.length > 30)) {
      setError("Up to 10 tags, each of 30 letters or fewer.");
      setBusy(false);
      return;
    }
    try {
      await api(`machines/${machine.id}/name`, {
        name,
        group,
        tags: chosen,
        note,
      });
      await onUpdated();
      setEditing(false);
    } catch (failure) {
      setError(
        failure instanceof Error
          ? failure.message
          : "Could not rename computer.",
      );
    } finally {
      setBusy(false);
    }
  }
  // Favourites are listed first; the star is kept with the account and grants nothing.
  async function toggleFavourite() {
    setBusy(true);
    setError("");
    try {
      await api(`machines/${machine.id}/favourite`, {
        favourite: !machine.favourite,
      });
      await onUpdated();
    } catch {
      setError("Could not change the favourite. Try again.");
    } finally {
      setBusy(false);
    }
  }
  const online = machine.online && !stale && !machine.revokedAt;
  const stateLabel = machine.revokedAt
    ? "Removed"
    : stale
      ? "Status unavailable"
      : machine.online
        ? "Online"
        : machine.bootState === "locked"
          ? "Locked"
          : machine.bootState === "signed-out"
            ? "Windows sign-in needed"
            : machine.bootState === "starting"
              ? hostReturning(machine.lastSeenAt)
                ? "Reconnecting…"
                : "App not connected"
              : machine.bootState === "asleep"
                ? "Asleep"
                : machine.bootState === "off"
                  ? "Off"
                  : "Offline";
  const panel = useRef<HTMLElement>(null);
  const sheet = useMediaQuery("(max-width: 1100px)");
  useModalSheet(panel, sheet);
  const close = useSheet(panel, onClose);
  // On a phone these details lie over everything: they leave so the computer's screen can be seen.
  const connecting = (start?: () => void) => {
    start?.();
    if (matchMedia("(max-width: 1100px)").matches) close();
  };
  async function copyId() {
    try {
      await navigator.clipboard.writeText(machine.id);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setError("Couldn’t copy. Select the ID and copy it manually.");
    }
  }
  return (
    <aside
      ref={panel}
      className="device-inspector"
      aria-label="Device details"
      // Shown as a bottom sheet over a dimmed page on narrow screens: a modal dialog there, a side panel otherwise.
      role={sheet ? "dialog" : undefined}
      aria-modal={sheet ? true : undefined}
      tabIndex={sheet ? -1 : undefined}
      onKeyDown={(event) => {
        // The shortcut's window closes itself on Escape, and leaves these details open.
        if ((event.target as Element).closest("dialog")) return;
        if (event.key === "Escape" && !busy) {
          event.stopPropagation();
          if (editing) setEditing(false);
          else close();
        }
      }}
    >
      <div className="inspector-top">
        <Character
          className="inspector-char"
          tone={toneFor(machine.id)}
          phone={machine.phone}
          mood={machine.revokedAt ? "locked" : online ? "awake" : "asleep"}
        />
        <div className="inspector-title">
          <h2 className="inspector-name" title={machine.name}>
            {machine.name}
          </h2>
          <p className={`inspector-state${online ? " is-online" : ""}`}>
            <span className="inspector-status-dot" aria-hidden="true" />
            {stateLabel}
          </p>
        </div>
        <div className="inspector-heading">
          <button
            type="button"
            className="inspector-favourite secondary"
            aria-pressed={Boolean(machine.favourite)}
            aria-label="Favourite"
            disabled={busy}
            title={
              machine.favourite
                ? "Remove from favourites"
                : "Add to favourites (listed first)"
            }
            onClick={() => void toggleFavourite()}
          >
            <span key={String(machine.favourite)} className="pop">
              {machine.favourite ? "★" : "☆"}
            </span>
          </button>
          <button
            className="secondary inspector-edit"
            ref={editButton}
            aria-label={`Edit ${machine.name}`}
            title="Edit name, group, tags and note"
            disabled={busy || Boolean(machine.revokedAt)}
            onClick={() => {
              setName(machine.name);
              setGroup(machine.group ?? "");
              setTags((machine.tags ?? []).join(", "));
              setNote(machine.note ?? "");
              setEditing(true);
            }}
          >
            <svg
              className="workspace-icon"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.9"
              strokeLinecap="round"
              strokeLinejoin="round"
              aria-hidden="true"
            >
              <path d="M4 20h4L19 9a2.8 2.8 0 0 0-4-4L4 16v4Z" />
              <path d="m13.5 6.5 4 4" />
            </svg>
          </button>
          <button
            className="secondary"
            ref={closeButton}
            aria-label="Close device details"
            onClick={close}
          >
            ×
          </button>
        </div>
      </div>
      {editing ? (
        <form
          className="inspector-rename"
          onSubmit={(event) => {
            void rename(event);
          }}
        >
          <label htmlFor="computer-name">Name</label>
          <input
            id="computer-name"
            value={name}
            onChange={(event) => setName(event.target.value)}
            required
            minLength={1}
            maxLength={80}
            autoFocus
          />
          <label htmlFor="computer-group">Group (optional)</label>
          <input
            id="computer-group"
            value={group}
            onChange={(event) => setGroup(event.target.value)}
            maxLength={40}
            placeholder="Home, Office, Family…"
          />
          <label htmlFor="computer-tags">Tags (optional)</label>
          <input
            id="computer-tags"
            value={tags}
            onChange={(event) => setTags(event.target.value)}
            maxLength={340}
            placeholder="Laptop, Windows 11…"
          />
          <label htmlFor="computer-note">Note (only you see it)</label>
          <textarea
            id="computer-note"
            value={note}
            onChange={(event) => setNote(event.target.value)}
            maxLength={1000}
            rows={3}
          />
          <div className="actions">
            <button disabled={busy}>{busy ? "Saving…" : "Save"}</button>
            <button
              type="button"
              className="secondary"
              disabled={busy}
              onClick={() => setEditing(false)}
            >
              Cancel
            </button>
          </div>
        </form>
      ) : machine.note || machine.tags?.length ? (
        <div className="inspector-about">
          {machine.tags && machine.tags.length > 0 && (
            <ul aria-label="Tags">
              {machine.tags.map((tag) => (
                <li key={tag}>{tag}</li>
              ))}
            </ul>
          )}
          {machine.note && <p>{machine.note}</p>}
        </div>
      ) : null}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      <div className="inspector-rest" hidden={editing}>
        {displays.length > 1 && (
          <label className="inspector-display">
            Display
            <select
              value={displayId ?? ""}
              onChange={(event) => {
                setDisplay(event.target.value);
                saveViewPreferences(machine.id, {
                  displays: event.target.value === ALL_DISPLAYS ? "all" : "one",
                });
              }}
            >
              {canShowAll && <option value={ALL_DISPLAYS}>All displays</option>}
              {displays.map((entry, index) => (
                <option key={entry.id} value={entry.primary ? "" : entry.id}>
                  Display {index + 1} · {entry.width}×{entry.height}
                  {entry.primary ? " · Primary" : ""}
                </option>
              ))}
            </select>
          </label>
        )}
        <div className="inspector-command">
          {onWake ? (
            <button
              disabled={busy || waking}
              onClick={() => connecting(onWake)}
              title="Wake it, then connect"
            >
              {waking ? "Waking…" : "Wake & connect"}
            </button>
          ) : (
            <button
              disabled={cannotConnect || !controlEnabled || !onRequestControl}
              onClick={() =>
                connecting(() =>
                  // Connect itself shows all displays when that is the choice, and also finds the way in when locked.
                  onRequestControl?.(
                    displayId === ALL_DISPLAYS ? undefined : displayId,
                  ),
                )
              }
              title={
                !controlEnabled
                  ? "Control is off on this server"
                  : trusted && machine.allowControl
                    ? "Connect with control, no prompt"
                    : "Request control; approve on the device"
              }
            >
              <WorkspaceIcon name="computers" /> Connect
            </button>
          )}
          <button
            className="secondary"
            disabled={cannotConnect || !onRequestView}
            onClick={() => connecting(() => onRequestView?.(displayId))}
          >
            {requesting ? "Requesting…" : "View only"}
          </button>
          {trusted &&
            machine.allowControl &&
            controlEnabled &&
            !machine.phone && (
              <>
                <button
                  className="secondary"
                  disabled={cannotConnect || !onRequestOnly}
                  onClick={() => connecting(() => onRequestOnly?.("files"))}
                  title="Copy files without its desktop"
                >
                  Files
                </button>
                <button
                  className="secondary"
                  disabled={cannotConnect || !onRequestOnly}
                  onClick={() => connecting(() => onRequestOnly?.("terminal"))}
                  title="Open PowerShell there without its desktop"
                >
                  Terminal
                </button>
                <button
                  className="secondary"
                  disabled={cannotConnect || !onRequestOnly}
                  onClick={() => connecting(() => onRequestOnly?.("check"))}
                  title="Find what is wrong with it, without its desktop"
                >
                  Check
                </button>
              </>
            )}
        </div>
        {unavailable && (
          <p className="inspector-availability" role="status">
            {gone || unavailable}
          </p>
        )}
        {!stale && <NeighbourLook machine={machine} />}
        {/* Asleep or off, its sign-in screen cannot be reached either. */}
        {onRequestSignIn &&
          !machine.revokedAt &&
          (online ||
            (machine.bootState !== "asleep" &&
              machine.bootState !== "off")) && (
            <SignInAccess
              machineId={machine.id}
              disabled={stale || requesting || busy || sessionActive}
              onOpen={onRequestSignIn}
            />
          )}
        <div
          className="inspector-tabs slides"
          ref={tabRow}
          role="tablist"
          aria-label="Details"
        >
          {TABS.map(([id, label]) => (
            <button
              key={id}
              role="tab"
              id={`inspector-tab-${id}`}
              aria-selected={tab === id}
              aria-controls={`inspector-panel-${id}`}
              tabIndex={tab === id ? 0 : -1}
              className={tab === id ? "is-active" : undefined}
              onClick={() => choose(id)}
              onKeyDown={(event) => {
                const move =
                  event.key === "ArrowRight"
                    ? 1
                    : event.key === "ArrowLeft"
                      ? -1
                      : 0;
                if (!move) return;
                event.preventDefault();
                const at = TABS.findIndex(([one]) => one === id);
                const next = TABS[(at + move + TABS.length) % TABS.length]![0];
                choose(next);
                setWay(move);
                document.getElementById(`inspector-tab-${next}`)?.focus();
              }}
            >
              {label}
            </button>
          ))}
        </div>
        <div
          ref={panels}
          onTouchStart={({ touches, target }) => {
            const touch = touches[0]!;
            // Not where a finger already means something else.
            swipe.current =
              touches.length > 1 ||
              (target as Element).closest("input, textarea, pre, table")
                ? null
                : { x: touch.clientX, y: touch.clientY };
          }}
          onTouchEnd={({ changedTouches }) => {
            const from = swipe.current;
            swipe.current = null;
            if (!from) return;
            const x = changedTouches[0]!.clientX - from.x;
            const y = changedTouches[0]!.clientY - from.y;
            if (Math.abs(x) < 60 || Math.abs(x) < 2 * Math.abs(y)) return;
            const at = TABS.findIndex(([one]) => one === tab) - Math.sign(x);
            if (TABS[at]) choose(TABS[at][0]);
          }}
        >
          <div className="inspector-panels" data-way={way}>
            {tab === "overview" && (
              <div
                role="tabpanel"
                id="inspector-panel-overview"
                aria-labelledby="inspector-tab-overview"
                className="inspector-panel"
              >
                {!machine.revokedAt && (
                  <Health machine={machine} live={online} />
                )}
                {!machine.revokedAt &&
                  !machine.phone &&
                  !machine.temporary &&
                  trusted &&
                  machine.allowControl &&
                  (online || machine.bootState === "locked") && (
                    <PowerActions
                      machine={machine}
                      disabled={stale || busy}
                      onRestart={onRestart}
                    />
                  )}
                <div className="access-rows">
                  {!machine.revokedAt && !machine.linux && (
                    <AccessChoice
                      label="When you connect"
                      level={
                        !trusted
                          ? "ask"
                          : machine.allowControl
                            ? "control"
                            : "view"
                      }
                      disabled={busy}
                      onLower={(level) =>
                        void lower(
                          level === "ask"
                            ? { mode: "attended" }
                            : { allowControl: false },
                        )
                      }
                    />
                  )}
                  {!machine.revokedAt && helpersShown && (
                    <AccessChoice
                      label="When helpers connect"
                      level={
                        machine.helpersUnattended === "off"
                          ? "ask"
                          : machine.helpersUnattended
                      }
                      disabled={busy}
                      onLower={(level) =>
                        void lower({
                          helpers: level === "ask" ? "off" : "view",
                        })
                      }
                    />
                  )}
                  {!online && (
                    <div>
                      <p>
                        <span>Last seen</span>
                        <strong>
                          {machine.lastSeenAt
                            ? new Date(machine.lastSeenAt).toLocaleString([], {
                                dateStyle: "medium",
                                timeStyle: "short",
                              })
                            : "Never"}
                        </strong>
                      </p>
                    </div>
                  )}
                </div>
                {machine.homeOnly && !machine.revokedAt && (
                  <p className="note">
                    Only from its own network. Change it on the computer.
                  </p>
                )}
                {trusted &&
                  machine.allowControl &&
                  !machine.revokedAt &&
                  (machine.canEndIdle || machine.idleMinutes) && (
                    <label className="idle-end">
                      <span>Disconnect me when I stop using it</span>
                      <select
                        value={machine.idleMinutes ?? ""}
                        disabled={busy}
                        onChange={(event) =>
                          void endWhenIdle(
                            event.target.value
                              ? Number(event.target.value)
                              : null,
                          )
                        }
                      >
                        <option value="">Never</option>
                        {IDLE_MINUTES.map((minutes) => (
                          <option key={minutes} value={minutes}>
                            {minutes === 60
                              ? "After 1 hour"
                              : `After ${minutes} minutes`}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                {!machine.revokedAt &&
                  (machine.canStayReachable || machine.stayReachable) && (
                    <label className="check-line computer-setting">
                      <input
                        type="checkbox"
                        checked={Boolean(machine.stayReachable)}
                        disabled={busy}
                        onChange={(event) =>
                          void setting(
                            "stay-reachable",
                            { on: event.target.checked },
                            "Could not change whether it stays reachable.",
                          )
                        }
                      />
                      <span>
                        Stay reachable while plugged in
                        <small>
                          The screen can go off, but the computer does not sleep
                          by itself while plugged in, so it uses more power and
                          may stay warm. On battery it sleeps as usual.
                        </small>
                      </span>
                    </label>
                  )}
                {trusted &&
                  machine.allowControl &&
                  !machine.revokedAt &&
                  (machine.canTerminalFinish || machine.terminalFinish) && (
                    <label className="check-line computer-setting">
                      <input
                        type="checkbox"
                        checked={Boolean(machine.terminalFinish)}
                        disabled={busy}
                        onChange={(event) =>
                          void setting(
                            "terminal-finish",
                            { on: event.target.checked },
                            "Could not change whether terminals may finish.",
                          )
                        }
                      />
                      <span>
                        Terminals may finish their work
                        <small>
                          A terminal opened with Let it finish runs on for up to
                          2 hours after the connection ends. Nothing can be
                          typed into it meanwhile.
                        </small>
                      </span>
                    </label>
                  )}
                {machine.terminalFinishingUntil && !machine.revokedAt && (
                  <p className="note terminal-finishing" role="status">
                    A terminal is finishing its work, until{" "}
                    {new Date(
                      machine.terminalFinishingUntil,
                    ).toLocaleTimeString([], { timeStyle: "short" })}
                    .{" "}
                    <button
                      type="button"
                      className="secondary"
                      disabled={busy}
                      onClick={() =>
                        void setting(
                          "terminal/stop",
                          {},
                          "Could not stop the terminal.",
                        )
                      }
                    >
                      Stop it
                    </button>
                  </p>
                )}
                {!trusted && !machine.revokedAt && (
                  <p className="note">
                    {machine.linux
                      ? "Someone at this computer allows each connection."
                      : machine.phone
                        ? "Turn on more in the app on the phone."
                        : "Turn on more in the Beacon Remote app there."}
                  </p>
                )}
                {machine.phone && !machine.revokedAt && (
                  <PhoneAlerts machineId={machine.id} />
                )}
              </div>
            )}
            {tab === "sharing" && (
              <div
                role="tabpanel"
                id="inspector-panel-sharing"
                aria-labelledby="inspector-tab-sharing"
                className="inspector-panel"
              >
                <SupportAccess
                  machineId={machine.id}
                  controlEnabled={controlEnabled}
                  disabled={Boolean(machine.revokedAt)}
                />
              </div>
            )}
            {tab === "history" && (
              <div
                role="tabpanel"
                id="inspector-panel-history"
                aria-labelledby="inspector-tab-history"
                className="inspector-panel"
              >
                <div className="inspector-history-bar">
                  <h3>Recent activity</h3>
                  <button
                    className="secondary"
                    disabled={historyLoading}
                    onClick={() => setHistoryRefresh((value) => value + 1)}
                  >
                    {historyLoading ? "Refreshing…" : "Refresh"}
                  </button>
                </div>
                {historyError && (
                  <p role="alert" className="error">
                    {historyError}
                  </p>
                )}
                {historyLoading && !history && <p role="status">Loading…</p>}
                {history && (
                  <>
                    {history.events.length ? (
                      <ul className="timeline">
                        {withoutRepeats(history.events, ({ action }) =>
                          activityLabel(action),
                        )
                          .slice(0, 6)
                          .map((event) => (
                            <li key={event.id}>
                              <strong>{activityLabel(event.action)}</strong>
                              <time dateTime={event.occurredAt}>
                                {when(event.occurredAt)}
                              </time>
                            </li>
                          ))}
                      </ul>
                    ) : (
                      <p className="note">No activity yet.</p>
                    )}
                    {Boolean(timeline?.changes.length) && (
                      <>
                        <h3>Last seven days</h3>
                        <ul className="timeline">
                          {timeline!.changes.slice(0, 10).map((change) => (
                            <li key={change.at + change.state}>
                              <strong>{changeLabel(change.state)}</strong>
                              <time dateTime={change.at}>
                                {when(change.at)}
                              </time>
                            </li>
                          ))}
                        </ul>
                      </>
                    )}
                    <h3>Recent sessions</h3>
                    {!history.sessionsAvailable ? (
                      <p className="note">
                        Session history is off on this server.
                      </p>
                    ) : history.sessions.length ? (
                      <ul className="timeline">
                        {history.sessions.slice(0, 6).map((session) => (
                          <li key={session.id}>
                            <strong>
                              {session.capability === "desktop:control"
                                ? "Control"
                                : "View only"}
                              {" · "}
                              {(session.status === "ended" &&
                                lasted(session.createdAt, session.endedAt)) ||
                                sessionState(session.status)}
                            </strong>
                            <time dateTime={session.createdAt}>
                              {when(session.createdAt)}
                            </time>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p className="note">No sessions yet.</p>
                    )}
                  </>
                )}
              </div>
            )}
            {tab === "more" && (
              <div
                role="tabpanel"
                id="inspector-panel-more"
                aria-labelledby="inspector-tab-more"
                className="inspector-panel"
              >
                <div className="inspector-id">
                  <span>Device ID</span>
                  <code>{machine.id}</code>
                  <button className="secondary" onClick={() => void copyId()}>
                    <span
                      key={String(copied)}
                      className={copied ? "pop" : undefined}
                    >
                      {copied ? "Copied" : "Copy"}
                    </span>
                  </button>
                </div>
                {shortcutForDevice(machine) && (
                  <div className="inspector-id">
                    <span>Desktop shortcut</span>
                    <code>{machine.name}</code>
                    <button
                      className="secondary"
                      onClick={() => setShortcutOpen(true)}
                    >
                      Create
                    </button>
                  </div>
                )}
                <IdentityKeyRow
                  identityKey={machine.identityKey}
                  removed={Boolean(machine.revokedAt)}
                  replacement={replacesRemoved}
                />
                <div className="inspector-manage">
                  <DeviceActions
                    machine={machine}
                    onRevoke={onRevoke}
                    onChanged={onUpdated}
                    onClear={onClear}
                  />
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
      {shortcutOpen && (
        <DeviceShortcut
          machine={machine}
          onClose={() => setShortcutOpen(false)}
        />
      )}
    </aside>
  );
}
