import { useCallback, useEffect, useState, type FormEvent } from "react";
import { fromBase64url, supportKeyCode } from "@beacon-remote/protocol";
import { api, ApiError } from "./api.js";
import type { ViewGrant } from "./LiveView.js";
import { SupportSessionPanel } from "./SupportSessionPanel.js";
import type { SessionRequest } from "./useSessionRequest.js";

type Capability = "desktop:view" | "desktop:control";
type Link = {
  id: string;
  label: string | null;
  capability: Capability;
  state: "waiting" | "connected" | "offline" | "ended" | "expired";
  endedBy: "technician" | "recipient" | "expired" | null;
  machineId: string | null;
  identityKey: string | null;
  name: string | null;
  expiresAtMillis: number;
  untilMillis: number | null;
  notes: string | null;
};

const STATE_TEXT: Record<Link["state"], string> = {
  waiting: "Waiting for them to open the link",
  connected: "Ready · waiting for you to connect",
  offline: "Their support program isn't responding",
  ended: "Finished",
  expired: "Link expired unused",
};

// Whose code was compared already, for this tab. A person's computer has a new key for each link.
const compared = {
  has: (id: string) => sessionStorage.getItem(`support-code-${id}`) === "same",
  add: (id: string) => sessionStorage.setItem(`support-code-${id}`, "same"),
};

/** Somebody else may have opened the link: the person reads the code in their window, and the helper compares. */
function CompareCode({
  identityKey,
  busy,
  onSame,
  onDifferent,
}: {
  identityKey: string;
  busy: boolean;
  onSame: () => void;
  onDifferent: () => void;
}) {
  const [code, setCode] = useState("");
  useEffect(() => {
    let live = true;
    const key = fromBase64url(identityKey);
    if (key)
      void supportKeyCode(key).then((value) => {
        if (live) setCode(value);
      });
    return () => {
      live = false;
    };
  }, [identityKey]);
  return (
    <div className="support-code">
      <p>
        Ask them to read you the code in their window. Is it{" "}
        <strong>{code || "…"}</strong>?
      </p>
      <span className="support-actions">
        <button disabled={busy || !code} onClick={onSame}>
          Same code
        </button>
        <button className="secondary" disabled={busy} onClick={onDifferent}>
          Different, end support
        </button>
      </span>
    </div>
  );
}

// A technician's support queue (ADR 0038): make a one-use link, send it, and connect when the person has run it.
export function SupportSessions({
  requestSession,
  sessionActive,
}: {
  requestSession: SessionRequest;
  sessionActive: boolean;
}) {
  const [links, setLinks] = useState<Link[] | null>(null);
  const [controlEnabled, setControlEnabled] = useState(false);
  const [label, setLabel] = useState("");
  const [control, setControl] = useState(false);
  const [fresh, setFresh] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [opened, setOpened] = useState<string | null>(null);
  const [loadError, setLoadError] = useState(false);
  const [, setComparedNow] = useState(0);

  const load = useCallback(async () => {
    try {
      setLinks((await api<{ links: Link[] }>("support-links")).links);
      setLoadError(false);
    } catch {
      setLoadError(true);
    }
  }, []);
  useEffect(() => {
    void load();
    api<{ controlEnabled?: boolean }>("media/config")
      .then((config) => setControlEnabled(config.controlEnabled === true))
      .catch(() => undefined);
    const timer = window.setInterval(() => void load(), 5000);
    return () => window.clearInterval(timer);
  }, [load]);

  async function create(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    setCopied(false);
    try {
      const made = await api<{ url: string }>("support-links", {
        capability:
          control && controlEnabled ? "desktop:control" : "desktop:view",
        ...(label.trim() ? { label: label.trim() } : {}),
      });
      setFresh(made.url);
      setLabel("");
      await load();
    } catch (failure) {
      setError(
        failure instanceof ApiError && failure.status === 429
          ? "You have too many open support links. End one first."
          : "Could not create the link. Try again.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function copy() {
    if (!fresh) return;
    try {
      await navigator.clipboard.writeText(fresh);
      setCopied(true);
    } catch {
      setError("Copy failed. Select the link and copy it.");
    }
  }
  async function end(id: string) {
    setBusy(true);
    try {
      await api(`support-links/${id}/end`, {});
      await load();
    } catch {
      setError("Could not end that support session.");
    } finally {
      setBusy(false);
    }
  }
  async function connect(link: Link, capability: Capability) {
    if (!link.machineId || sessionActive || busy || loadError) return;
    setBusy(true);
    setError("");
    try {
      await requestSession(async () => {
        const grant = await api<ViewGrant>(
          `machines/${link.machineId}/sessions`,
          { source: "desktop", capability },
        );
        return { grant, name: link.name ?? "Support session" };
      });
    } catch (failure) {
      setError(
        failure instanceof ApiError && failure.status === 409
          ? "That computer is already in a session."
          : "Could not connect. They may have closed it.",
      );
    } finally {
      setBusy(false);
    }
  }

  const sameCode = (link: Link) =>
    link.machineId !== null && compared.has(link.machineId);
  const open = (links ?? []).filter(
    (link) => link.state !== "ended" && link.state !== "expired",
  );
  const done = (links ?? []).filter(
    (link) => link.state === "ended" || link.state === "expired",
  );
  return (
    <section className="workspace-panel support-queue">
      <div className="workspace-panel-heading">
        <h2>Support sessions</h2>
      </div>
      <div className="assist-panel-body">
        <p>Send a one-use link. They approve the connection.</p>
        <form className="support-form" onSubmit={create}>
          <label>
            Who is this for? (optional)
            <input
              value={label}
              onChange={(event) => setLabel(event.target.value)}
              maxLength={60}
              placeholder="Mum's laptop"
              autoComplete="off"
            />
          </label>
          {controlEnabled && (
            <label className="check">
              <input
                type="checkbox"
                checked={control}
                onChange={(event) => setControl(event.target.checked)}
              />{" "}
              Also ask to control their computer
            </label>
          )}
          <button type="submit" disabled={busy}>
            New support session
          </button>
        </form>
        {fresh && (
          <div className="support-fresh">
            <input readOnly value={fresh} aria-label="Support link" />
            <button type="button" className="secondary" onClick={copy}>
              {copied ? "Copied" : "Copy link"}
            </button>
            <p className="note">
              Works once, for 24 hours. Send it only to the person you’re
              helping.
            </p>
          </div>
        )}
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        {loadError && (
          <p className="error" role="alert">
            Couldn’t refresh support sessions.{" "}
            <button className="secondary" onClick={() => void load()}>
              Try again
            </button>
          </p>
        )}
        {links === null && !loadError && (
          <p role="status">Loading support sessions…</p>
        )}
        {open.length > 0 && (
          <ul className="support-list">
            {open.map((link) => (
              <li key={link.id}>
                <span>
                  {link.name ?? link.label ?? "Support link"}
                  <small>
                    {link.label && link.name ? `${link.label} · ` : ""}
                    {STATE_TEXT[link.state]} ·{" "}
                    {link.capability === "desktop:control"
                      ? "view and control"
                      : "view only"}
                  </small>
                </span>
                <span className="support-actions">
                  {link.state === "connected" && sameCode(link) && (
                    <>
                      <button
                        className="secondary"
                        disabled={busy || sessionActive || loadError}
                        onClick={() => void connect(link, "desktop:view")}
                      >
                        View
                      </button>
                      {link.capability === "desktop:control" && (
                        <button
                          disabled={busy || sessionActive || loadError}
                          onClick={() => void connect(link, "desktop:control")}
                        >
                          Control
                        </button>
                      )}
                    </>
                  )}
                  {link.machineId && sameCode(link) && (
                    <button
                      className="secondary"
                      onClick={() =>
                        setOpened(opened === link.id ? null : link.id)
                      }
                    >
                      {opened === link.id ? "Hide" : "Chat and notes"}
                    </button>
                  )}
                  <button
                    className="secondary"
                    disabled={busy}
                    onClick={() => void end(link.id)}
                  >
                    {link.state === "waiting" ? "Cancel" : "End support"}
                  </button>
                </span>
                {link.identityKey && link.machineId && !sameCode(link) && (
                  <CompareCode
                    identityKey={link.identityKey}
                    busy={busy}
                    onSame={() => {
                      compared.add(link.machineId!);
                      setComparedNow((count) => count + 1);
                    }}
                    onDifferent={() => void end(link.id)}
                  />
                )}
                {opened === link.id && link.machineId && (
                  <SupportSessionPanel
                    machineId={link.machineId}
                    linkId={link.id}
                    notes={link.notes ?? ""}
                    onHandedOver={() => {
                      setOpened(null);
                      void load();
                    }}
                  />
                )}
              </li>
            ))}
          </ul>
        )}
        {done.length > 0 && (
          <details className="support-history">
            <summary>Recent ({done.length})</summary>
            <ul className="support-list">
              {done.map((link) => (
                <li key={link.id}>
                  <span>
                    {link.name ?? link.label ?? "Support link"}
                    <small>
                      {link.notes ? `${link.notes.slice(0, 80)} · ` : ""}
                      {link.state === "expired"
                        ? STATE_TEXT.expired
                        : `Ended by ${
                            link.endedBy === "recipient"
                              ? "them"
                              : link.endedBy === "expired"
                                ? "the time limit"
                                : "you"
                          }`}
                    </small>
                  </span>
                </li>
              ))}
            </ul>
          </details>
        )}
      </div>
    </section>
  );
}
