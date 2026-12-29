import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { fromBase64url, keyFingerprint } from "@beacon-remote/protocol";
import { api } from "./api.js";
import { wakeSignIn } from "./signin-wake.js";
import {
  approveOn,
  browserLabel,
  BrowserTooOld,
  forgetViewerKey,
  viewerKey,
  type Browsers,
  type ViewerKey,
} from "./viewer-key.js";

// ADR 0078: the computer lets in only browsers it approved. This asks for that once, and lets an approved browser approve or
// remove others.

async function change(method: "PUT" | "DELETE", path: string, body?: unknown) {
  const response = await fetch(`/api/${path}`, {
    method,
    credentials: "same-origin",
    headers: body === undefined ? {} : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return response.status;
}
/** Tells the server which key this browser uses, with a new key if the old one was removed. */
async function registered(): Promise<ViewerKey> {
  for (let attempt = 0; attempt < 2; attempt++) {
    const viewer = await viewerKey();
    const status = await change("PUT", "browsers/this", {
      viewerKey: viewer.key,
      label: browserLabel(navigator.userAgent),
    });
    if (status === 200) return viewer;
    if (status !== 410) break;
    await forgetViewerKey();
  }
  throw new Error("Could not register this browser");
}

const APPROVED = "beacon-remote-approved-on";
const remembered = (machineId: string) => {
  try {
    return localStorage.getItem(`${APPROVED}:${machineId}`) === "1";
  } catch {
    return false;
  }
};
const remember = (machineId: string, approved: boolean) => {
  try {
    if (approved) localStorage.setItem(`${APPROVED}:${machineId}`, "1");
    else localStorage.removeItem(`${APPROVED}:${machineId}`);
  } catch {
    // Only saves a moment at the next connection.
  }
};

type State = "checking" | "open" | "waiting" | "approved" | "error" | "old";

/** Shows the connection once the computer has approved this browser; until then, how to approve it. */
export function ApprovedBrowser({
  machineId,
  name,
  onClose,
  children,
}: {
  machineId: string;
  name: string;
  onClose: () => void;
  children: ReactNode;
}) {
  // What was true last time opens the connection at once; the computer still decides, and the check below corrects it.
  const [state, setState] = useState<State>(() =>
    remembered(machineId) ? "open" : "checking",
  );
  const [others, setOthers] = useState(false);
  const card = useRef<HTMLElement>(null);
  const [code, setCode] = useState("");
  useEffect(() => {
    let done = false;
    let waited = false;
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let viewer: ViewerKey | undefined;
    const look = async () => {
      try {
        viewer ??= await registered();
        const all = await api<Browsers>("browsers");
        if (done) return;
        setCode(viewer.code);
        const own = all.machines.find((item) => item.id === machineId);
        const machine = own ?? all.shared.find((item) => item.id === machineId);
        // Without a sign-in service there is no list to be on; the connection says what is missing itself.
        const approved = !machine || machine.approved.includes(viewer.key);
        remember(machineId, approved && machine !== undefined);
        // On somebody else's computer no browser can approve another.
        setOthers((own?.approved.length ?? 0) > 0);
        if (approved && waited) {
          // The computer got ready when Connect was pressed and stopped waiting after a minute: ask it again.
          setState("approved");
          await wakeSignIn(machineId, abort.signal);
          if (done) return;
        }
        setState(approved ? "open" : "waiting");
        if (approved) return;
        waited = true;
      } catch (failure) {
        if (done) return;
        if (failure instanceof BrowserTooOld) {
          setState("old");
          return;
        }
        setState((now) => (now === "open" ? now : "error"));
      }
      timer = setTimeout(() => void look(), 2000);
    };
    void look();
    return () => {
      done = true;
      abort.abort();
      clearTimeout(timer);
    };
  }, [machineId]);
  useEffect(() => {
    if (state === "waiting" || state === "old")
      card.current?.scrollIntoView({ block: "start", behavior: "smooth" });
  }, [state]);
  // Going elsewhere gives up waiting; an open connection goes on (minimized).
  const leave = useRef(onClose);
  leave.current = onClose;
  useEffect(() => {
    if (state === "open") return;
    const left = () => leave.current();
    window.addEventListener("hashchange", left);
    return () => window.removeEventListener("hashchange", left);
  }, [state]);
  if (state === "open") return children;
  return (
    <section
      ref={card}
      className="quiet-panel approve-browser"
      aria-live="polite"
    >
      <h2>
        {state === "waiting"
          ? `Approve this browser on ${name}`
          : state === "approved"
            ? "Approved. Connecting…"
            : state === "old"
              ? "This browser needs an update"
              : "Checking this browser…"}
      </h2>
      {state === "waiting" && (
        <>
          <p>Only once. Check that the code there is the same:</p>
          <p className="approve-browser-code">
            {/* In groups, so a narrow screen breaks it between them and never inside one. */}
            <code aria-label={code}>
              {code.split("-").map((group, index) => (
                <span key={index}>{group}</span>
              ))}
            </code>
          </p>
          <ul>
            {others && (
              <li>
                <strong>A browser you already use</strong>
                <span>Settings › Security › Approved browsers</span>
              </li>
            )}
            <li>
              <strong>{others ? `Or ${name} itself` : `On ${name}`}</strong>
              <span>
                Beacon Remote › Unattended › Windows sign-in screen › Approve a
                browser
              </span>
            </li>
          </ul>
          <p role="status" className="approve-browser-wait">
            Waiting. It connects by itself.
          </p>
        </>
      )}
      {state === "error" && (
        <p role="alert" className="error">
          Could not check this browser. Trying again. Private windows may not
          work.
        </p>
      )}
      {state === "old" && (
        <p role="alert">
          It is too old to keep the key that {name} knows it by. Update it, or
          use a current Chrome, Edge, Firefox or Safari, then connect again.
        </p>
      )}
      <button type="button" className="secondary" onClick={onClose}>
        Cancel
      </button>
    </section>
  );
}

/** Settings: the account's browsers, with Approve for new ones and Remove. */
export function BrowserApprovals() {
  const [all, setAll] = useState<Browsers | null>(null);
  const [viewer, setViewer] = useState<ViewerKey | null>(null);
  const [codes, setCodes] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [failed, setFailed] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const load = useCallback(async () => {
    const own = await registered();
    const next = await api<Browsers>("browsers");
    const named = await Promise.all(
      next.browsers.map(async ({ viewerKey: key }) => {
        const raw = fromBase64url(key);
        return [key, raw ? await keyFingerprint(raw) : ""] as const;
      }),
    );
    setViewer(own);
    setCodes(Object.fromEntries(named));
    setAll(next);
    setFailed(false);
  }, []);
  useEffect(() => {
    const again = () => void load().catch(() => setFailed(true));
    again();
    const timer = setInterval(again, 5000);
    return () => clearInterval(timer);
  }, [load]);
  if (failed && !all)
    return (
      <div className="quiet-panel">
        <h2>Approved browsers</h2>
        <p role="alert" className="error">
          Could not load your browsers.
        </p>
      </div>
    );
  if (!all || !viewer) return null;
  // Where this browser may speak for another.
  const mine = all.machines.filter((item) =>
    item.approved.includes(viewer.key),
  );
  const approve = async (key: string) => {
    setBusy(true);
    setNote("");
    try {
      const wanted = mine.filter((item) => !item.approved.includes(key));
      const made = await Promise.all(
        wanted.map((item) => approveOn(item, viewer, key)),
      );
      const good = made.filter((item) => item !== null);
      if (good.length) await api("browsers/approvals", { approvals: good });
      setNote(
        good.length === wanted.length
          ? "Approved"
          : "Some were not approved. Connect to them once from this browser, then try again.",
      );
      await load();
    } catch {
      setNote("That did not work. Please try again.");
    } finally {
      setBusy(false);
    }
  };
  const remove = async (id: string) => {
    setBusy(true);
    const status = await change("DELETE", `browsers/${id}`).catch(() => 0);
    setNote(
      status === 200
        ? "Removed and signed out"
        : "That did not work. Please try again.",
    );
    await load().catch(() => setFailed(true));
    setBusy(false);
  };
  // This one, then those waiting for an answer that may be given here, then the rest, last used first.
  const waits = (key: string) =>
    mine.some((item) => !item.approved.includes(key)) &&
    !all.machines.some((item) => item.approved.includes(key));
  const rank = ({ viewerKey: key }: Browsers["browsers"][number]) =>
    key === viewer.key ? 0 : waits(key) ? 1 : 2;
  const listed = [...all.browsers].sort((a, b) => rank(a) - rank(b));
  const shown = showAll ? listed : listed.slice(0, 5);
  return (
    <div className="quiet-panel approved-browsers">
      <h2>Approved browsers</h2>
      <p>
        {mine.length || !all.machines.length
          ? "Approve a browser only if its screen shows the same code."
          : "This browser is not approved itself, so it cannot approve others."}
      </p>
      {note && (
        <p role="status" className="notice">
          {note}
        </p>
      )}
      <ul className="history-list">
        {shown.map((browser) => {
          const own = browser.viewerKey === viewer.key;
          const on = all.machines.filter((item) =>
            item.approved.includes(browser.viewerKey),
          );
          const missing = mine.some(
            (item) => !item.approved.includes(browser.viewerKey),
          );
          return (
            <li key={browser.id}>
              <strong>
                {browser.label}
                {own ? " (this browser)" : ""}
              </strong>
              <span>
                <code>{codes[browser.viewerKey]}</code>
              </span>
              <span>
                {on.length
                  ? `Approved on ${on.map((item) => item.name).join(", ")}`
                  : "Not approved"}
              </span>
              {!own && missing && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void approve(browser.viewerKey)}
                >
                  Approve
                </button>
              )}
              {!own && (
                <button
                  type="button"
                  className="secondary"
                  disabled={busy}
                  onClick={() => void remove(browser.id)}
                >
                  Remove
                </button>
              )}
            </li>
          );
        })}
      </ul>
      {listed.length > 5 && (
        <button
          type="button"
          className="secondary"
          onClick={() => setShowAll(!showAll)}
        >
          {showAll ? "Show fewer" : `Show all ${listed.length}`}
        </button>
      )}
    </div>
  );
}
