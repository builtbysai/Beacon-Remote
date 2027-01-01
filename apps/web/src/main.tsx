import { useEffect, useRef, useState, type FormEvent } from "react";
import { turnPage } from "./page-turn.js";
import { createRoot } from "react-dom/client";
import type { Machine } from "@beacon-remote/protocol";
import {
  ALL_DISPLAYS,
  signinAuthorityState,
  type ViewerPlace,
} from "@beacon-remote/protocol";
import {
  opensWithAllDisplays,
  saveViewPreferences,
} from "./view-preferences.js";
import { wakeSignIn } from "./signin-wake.js";
import { startingLabel } from "./computer-status.js";
import { desktopAfterSignIn } from "./signin-handoff.js";
import {
  favouritesFirst,
  inChoice,
  matchesSearch,
  tagsInUse,
} from "./address-book.js";
import { ErrorBoundary } from "./ErrorBoundary.js";
import { watchForErrors } from "./error-reports.js";
import "./style.css";
import "./viewer.css";
import { LiveView, displayChoiceName, type ViewGrant } from "./LiveView.js";
import { keepPageFresh } from "./fresh-page.js";
import { pillStatus, type ViewerState } from "./viewer-bars.js";
import { keep, readChoice, readText } from "./tab-memory.js";
import { lastFrame } from "./last-frame.js";
import { SignInView } from "./SignInView.js";
import {
  Brand,
  noticeFromHash,
  ProductPage,
  pageFromHash,
  promptFromHash,
} from "./Product.js";
import { NoticePage } from "./NoticePage.js";
import { Contact } from "./Contact.js";
import { LiveCharacter } from "./LiveCharacter.js";
import { Character, toneFor } from "./Characters.js";
import { api, ApiError } from "./api.js";
import { AccountPanels } from "./AccountPanels.js";
import { ApprovedBrowser } from "./ApprovedBrowsers.js";
import { startEventLog, watchEvents } from "./event-log.js";
import { Notifications, type Prompt } from "./Notifications.js";
import { AddDevice, isAddPage } from "./AddDevice.js";
import { PairComputer } from "./PairComputer.js";
import { ApproveComputer } from "./ApproveComputer.js";
import { clearPairRequest, takePairRequest } from "./pair-request.js";
import { SessionHistory } from "./SessionHistory.js";
import { namedBrowser } from "./viewer-key.js";
import { Dialog } from "./Dialog.js";
import { whyAway } from "./trouble.js";
import { ComputerInspector } from "./ComputerInspector.js";
import { replacesRemoved } from "./computer-replacement.js";
import { AssistPanel, type Administered } from "./AssistPanel.js";
import { SupportInvite } from "./SupportInvite.js";
import { AccountMenu } from "./AccountMenu.js";
import { startApp, useOnline } from "./install-app.js";
import { useBackKey, useSlidingPill } from "./motion.js";
import { ThemePicker, readTheme, saveTheme } from "./ThemePicker.js";
import { WorkspaceIcon, workspaceItems } from "./WorkspaceIcon.js";
import { resolveViewRequest } from "./view-request.js";
import { readView, forgetView } from "./resume-view.js";
import type { SharedAccess } from "./useSessionRequest.js";
import {
  waitForRestartAccess,
  type RestartStage,
} from "./restart-reconnect.js";
import {
  ForgotForm,
  SignupForm,
  VerifyEmail,
  useEntryConfig,
} from "./AccountEntry.js";
import {
  EmailedLink,
  googleResult,
  SignInMethods,
  type SignedIn,
} from "./SignInMethods.js";
import {
  deviceFromHash,
  deviceWaiting,
  openingFor,
  rememberDevice,
  takeDevice,
} from "./device-shortcut.js";

// How long Connect waits for a computer that is still starting.
const STARTING_MS = 45_000;

// Fragments stay out of HTTP/access logs; remove the bearer from browser history.
const invitation = new URLSearchParams(window.location.hash.slice(1)).get(
  "invite",
);
const recovery = new URLSearchParams(window.location.hash.slice(1)).get(
  "recover",
);
const verification = new URLSearchParams(window.location.hash.slice(1)).get(
  "verify",
);
const emailedLink = new URLSearchParams(window.location.hash.slice(1)).get(
  "login",
);
// Back from Google: how it went, and where that belongs.
const googleBack = googleResult(window.location.hash);
if (googleBack) window.history.replaceState(null, "", googleBack.page);
if (invitation || recovery || verification || emailedLink)
  window.history.replaceState(null, "", window.location.pathname);

// A desktop shortcut to one device (#device=…): kept for this tab, so it opens once signed in, even after Google.
function takeDeviceLink() {
  const id = deviceFromHash(window.location.hash);
  if (!id) return false;
  rememberDevice(id);
  window.history.replaceState(null, "", "#computers");
  return true;
}
takeDeviceLink();

// A computer asking to be added (#pair=…): read first, so the address is already #computers below.
const pairRequested = takePairRequest();

// A technician's support link: the token stays in the address so a reload keeps the page working.
function supportFromHash(): string | null {
  const token = new URLSearchParams(window.location.hash.slice(1)).get(
    "support",
  );
  return token && /^[A-Za-z0-9_-]{32}$/.test(token) ? token : null;
}

function lastSeen(iso: string): string {
  const minutes = Math.max(
    0,
    Math.round((Date.now() - Date.parse(iso)) / 60000),
  );
  if (minutes < 1) return "Just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.round(hours / 24);
  return days === 1 ? "Yesterday" : `${days} days ago`;
}

function App() {
  type SignInIntent = {
    machineId: string;
    name: string;
    abort: AbortController;
    startWith?: "terminal" | "files" | "check";
    goOn?: ViewerPlace;
    /** Somebody else's computer (ADR 0097), which is not in this account's list. */
    identityKey?: string;
    restart?: { active: boolean; abort: AbortController };
  };
  const signInContext = useRef<SignInIntent | null>(null);
  const pairingRefresh = useRef<AbortController | null>(null);
  const assistEpoch = useRef(0);
  const knownSignedIn = useRef(false);
  const [signInView, setSignInView] = useState<SignInIntent | null>(null);
  function closeSignIn() {
    signInContext.current?.abort.abort();
    signInContext.current = null;
    setSignInView(null);
    bridging.current = false;
    if (bridgeTimer.current) clearTimeout(bridgeTimer.current);
    bridgeTimer.current = null;
  }
  // Sign-in to desktop as one view: the desktop view opens underneath while the sign-in view stays on top with its
  // last picture, and the sign-in view goes once the desktop shows its first frame (or after 15 s at the latest).
  const bridgeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const bridging = useRef(false);
  function desktopShown() {
    if (!bridging.current) return;
    closeSignIn();
  }
  const viewContext = useRef({ active: false });
  const connecting = useRef<AbortController | null>(null);
  const recoveryAttempted = useRef(false);
  const manualViewEpoch = useRef(0);
  const restartContext = useRef({
    active: false,
    abort: new AbortController(),
  });
  const [restarting, setRestarting] = useState<{
    name: string;
    stage: RestartStage;
  } | null>(null);
  const [page, setPage] = useState(pageFromHash);
  const [asked, setAsked] = useState(promptFromHash);
  // Counts the shortcuts opened in this tab; the device itself waits in the tab's storage.
  const [deviceAsked, setDeviceAsked] = useState(0);
  const [supportToken, setSupportToken] = useState(supportFromHash);
  const [theme, setTheme] = useState(readTheme);
  // The device list opens as it was left in this tab, after a reload or a new version of the site.
  const [search, setSearch] = useState(() => readText("device-search", 100));
  const [filter, setFilter] = useState<string>(() =>
    readChoice("device-filter", ["all", "online", "offline", "revoked"], "all"),
  );
  const [groupFilter, setGroupFilter] = useState(() =>
    readText("device-group", 120),
  );
  useEffect(() => keep("device-search", search), [search]);
  useEffect(() => keep("device-filter", filter), [filter]);
  useEffect(() => keep("device-group", groupFilter), [groupFilter]);
  const [selected, setSelected] = useState<string | null>(null);
  const [showPassword, setShowPassword] = useState(false);
  const [usePassword, setUsePassword] = useState(false);
  const navRow = useRef<HTMLElement>(null);
  const chipRow = useRef<HTMLDivElement>(null);
  const [publicMenuOpen, setPublicMenuOpen] = useState(false);
  useEffect(() => {
    const change = () => {
      if (takeDeviceLink()) setDeviceAsked((count) => count + 1);
      const pairing = takePairRequest();
      if (pairing) setPairRequest(pairing);
      assistEpoch.current++;
      connecting.current?.abort();
      // Another page, or the phone's Back: what is open goes on, out of the way.
      if (viewNow.current || signInContext.current) setMinimized(true);
      pairingRefresh.current?.abort();
      if (!signInContext.current) cancelRestart();
      viewContext.current.active = false;
      const hash = window.location.hash;
      setEntry(
        hash === "#signup" ? "signup" : hash === "#forgot" ? "forgot" : null,
      );
      setSupportToken(supportFromHash());
      setPage(pageFromHash());
      setAsked(promptFromHash());
      setPairOpen(false);
      setPublicMenuOpen(false);
      setSelected(null);
      setError("");
      setChallenge(null);
      setUnconfirmed(false);
      setShowPassword(false);
    };
    const turn = () => turnPage(change, viewNow.current !== null);
    window.addEventListener("hashchange", turn);
    return () => window.removeEventListener("hashchange", turn);
  }, []);
  useEffect(() => {
    saveTheme(theme);
    const preference = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme =
        theme === "system" ? (preference.matches ? "dark" : "light") : theme;
      // The phone's own bars take the page's colour.
      document
        .querySelector('meta[name="theme-color"]')
        ?.setAttribute(
          "content",
          getComputedStyle(document.documentElement)
            .getPropertyValue("--bg")
            .trim(),
        );
    };
    apply();
    preference.addEventListener("change", apply);
    return () => preference.removeEventListener("change", apply);
  }, [theme]);
  const [invite, setInvite] = useState(invitation);
  const [recoverToken, setRecoverToken] = useState(recovery);
  const [recovered, setRecovered] = useState(false);
  const [verifyToken, setVerifyToken] = useState(verification);
  const [loginToken, setLoginToken] = useState(emailedLink);
  const [entry, setEntry] = useState<"signup" | "forgot" | null>(() =>
    window.location.hash === "#signup"
      ? "signup"
      : window.location.hash === "#forgot"
        ? "forgot"
        : null,
  );
  const [unconfirmed, setUnconfirmed] = useState(false);
  const entryConfig = useEntryConfig();
  const [machines, setMachines] = useState<Machine[] | null>(null);
  const [error, setError] = useState("");
  const [googleNote, setGoogleNote] = useState(googleBack?.message ?? "");
  const [pairOpen, setPairOpen] = useState(false);
  const [pairRequest, setPairRequest] = useState(pairRequested);
  const addComputer = useRef<HTMLButtonElement>(null);
  const pairClosed = useRef(false);
  useEffect(() => {
    // Once the window is gone: while it is still there, nothing behind it can take the focus.
    if (pairOpen || !pairClosed.current) return;
    pairClosed.current = false;
    addComputer.current?.focus();
  }, [pairOpen]);
  const [busy, setBusy] = useState(false);
  // The computer being woken by "Wake & connect", if any.
  const [waking, setWaking] = useState<string | null>(null);
  // The computer whose Connect is waiting for it to finish starting.
  const [awaited, setAwaited] = useState<string | null>(null);
  const [challenge, setChallenge] = useState<string | null>(
    googleBack?.challenge ?? null,
  );
  const [stale, setStale] = useState(false);
  // Until the server has answered once, nobody knows whether this browser is signed in.
  const [firstAnswer, setFirstAnswer] = useState<
    "awaited" | "missing" | "came"
  >("awaited");
  const answered = useRef(false);
  answered.current = firstAnswer === "came";
  const online = useOnline();
  const [, setClock] = useState(Date.now());
  const [mediaEnabled, setMediaEnabled] = useState(false);
  const [controlEnabled, setControlEnabled] = useState(false);
  const [minimized, setMinimized] = useState(false);
  const [view, setView] = useState<{
    grant: ViewGrant;
    name: string;
    machineId?: string;
    displayId?: string;
    // Set for a computer that somebody else shares.
    shared?: SharedAccess;
  } | null>(null);
  const viewNow = useRef(view);
  viewNow.current = view;
  // How the open connection is doing, for the bar that stands for it while it is minimized.
  const [viewerState, setViewerState] = useState<ViewerState>("connecting");
  // Whether the open connection has shown its picture yet: until then the bar says connecting, not reconnecting.
  const [shownOnce, setShownOnce] = useState(false);
  useEffect(() => {
    if (viewerState === "viewing") setShownOnce(true);
  }, [viewerState]);
  useEffect(() => setShownOnce(false), [view?.grant.id, signInView]);
  // A minimized viewer is hidden; left in full screen it would leave the screen black.
  useEffect(() => {
    if (minimized && document.fullscreenElement)
      void document.exitFullscreen().catch(() => {});
  }, [minimized]);
  useEffect(() => {
    if (!view && !signInView) setMinimized(false);
  }, [view, signInView]);
  // Back shows the page again; the connection goes on, as with the arrow at the top.
  useBackKey(Boolean(view || signInView) && !minimized, () => {
    connecting.current?.abort();
    setMinimized(true);
  });
  // Nothing would be lost by loading the page again: no connection, no emailed link or pairing code being used, and
  // either a page that only shows things or one that was opened just now.
  const nothingToLose = useRef<(moved: boolean) => boolean>(() => false);
  nothingToLose.current = (moved) =>
    !viewNow.current &&
    !signInContext.current &&
    !busy &&
    !waking &&
    !awaited &&
    !restarting &&
    !pairOpen &&
    !pairRequest &&
    !challenge &&
    !invite &&
    !recoverToken &&
    !verifyToken &&
    !loginToken &&
    !supportToken &&
    !entry &&
    (moved || (!selected && ["computers", "home"].includes(page)));
  useEffect(() => keepPageFresh((moved) => nothingToLose.current(moved)), []);
  useEffect(() => setError(""), [page]);
  const signedIn = machines !== null;
  useEffect(() => {
    if (signedIn) startEventLog();
  }, [signedIn]);
  // A signed-in visitor who opens the bare site goes straight to their computers; the product page stays one click
  // away (the brand link, #home).
  useEffect(() => {
    if (signedIn && window.location.hash === "")
      window.location.replace("#computers");
  }, [signedIn]);
  knownSignedIn.current = signedIn;
  const assistGeneration = assistEpoch.current;
  useEffect(
    () => () => {
      pairingRefresh.current?.abort();
      connecting.current?.abort();
      viewContext.current.active = false;
      // A sign-in screen opened after a restart belongs to it, and stays open on another page.
      if (signInContext.current) return;
      restartContext.current.active = false;
      restartContext.current.abort.abort();
    },
    [page, signedIn],
  );
  useEffect(
    () => () => {
      restartContext.current.active = false;
      restartContext.current.abort.abort();
      signInContext.current?.abort.abort();
      signInContext.current = null;
      setSignInView(null);
    },
    [signedIn],
  );
  function cancelRestart() {
    manualViewEpoch.current++;
    if (signInContext.current?.restart === restartContext.current)
      closeSignIn();
    restartContext.current.active = false;
    restartContext.current.abort.abort();
    setRestarting(null);
  }
  async function reconnectAfterRestart(
    machine: Machine,
    previousInstance: string | null,
  ) {
    if (!viewContext.current.active) return;
    connecting.current?.abort();
    cancelRestart();
    const context = { active: true, abort: new AbortController() };
    // Discard in-flight requests/resume replies from before the restart intent.
    viewContext.current.active = false;
    const pageContext = { active: true };
    viewContext.current = pageContext;
    restartContext.current = context;
    const isCurrent = () =>
      context.active && pageContext.active && !context.abort.signal.aborted;
    const capability =
      view?.machineId === machine.id
        ? (view.grant.capability ?? "desktop:view")
        : "desktop:control";
    const displayId =
      view?.machineId === machine.id ? view.displayId : undefined;
    setRestarting({ name: machine.name, stage: "restarting" });
    setError("");
    const previous = view;
    setView(null);
    forgetView();
    if (previous)
      void api(`sessions/${previous.grant.id}/stop`, {}).catch(() => {});
    try {
      const destination = await waitForRestartAccess({
        machineId: machine.id,
        previousInstance,
        capability,
        isCurrent,
        progress: (stage) => {
          if (isCurrent()) setRestarting({ name: machine.name, stage });
        },
        observeSignIn: controlEnabled
          ? () =>
              api<unknown>(
                `machines/${machine.id}/signin-authority`,
                undefined,
                AbortSignal.any([
                  context.abort.signal,
                  AbortSignal.timeout(3000),
                ]),
              )
          : undefined,
        wakeSignIn: () => wakeSignIn(machine.id, context.abort.signal),
        observe: async () =>
          (
            await api<{ machines: Machine[] }>(
              "machines",
              undefined,
              AbortSignal.any([
                context.abort.signal,
                AbortSignal.timeout(15000),
              ]),
            )
          ).machines,
      });
      if (!destination || !isCurrent()) return;
      const ready = destination.machine;
      if (destination.kind === "sign-in") {
        const abort = new AbortController();
        context.abort.signal.addEventListener("abort", () => abort.abort(), {
          once: true,
          signal: abort.signal,
        });
        const intent = {
          machineId: ready.id,
          name: ready.name,
          abort,
          restart: context,
        };
        signInContext.current = intent;
        setSignInView(intent);
        return;
      }
      const grant = await api<ViewGrant>(`machines/${machine.id}/sessions`, {
        source: "desktop",
        capability,
        requirePolicy: true,
        ...(await namedBrowser()),
        ...(displayId ? { displayId } : {}),
      });
      await resolveViewRequest(
        Promise.resolve(grant),
        () => isCurrent() && grant.approval === "policy",
        (accepted) =>
          setView({
            grant: accepted,
            name: ready.name,
            machineId: ready.id,
            displayId,
          }),
        (unused) => api(`sessions/${unused.id}/stop`, {}),
      );
      if (isCurrent() && grant.approval !== "policy")
        throw new Error("Stopped. Unattended access changed.");
    } catch (failure) {
      if (isCurrent())
        setError(
          failure instanceof Error
            ? failure.message
            : "Could not reconnect after restart.",
        );
    } finally {
      if (restartContext.current === context) {
        context.active = false;
        setRestarting(null);
      }
    }
  }
  function restartCallback(machine: Machine) {
    const epoch = manualViewEpoch.current;
    return (previousInstance: string | null) => {
      if (epoch === manualViewEpoch.current && viewContext.current.active)
        void reconnectAfterRestart(machine, previousInstance);
    };
  }
  useEffect(() => {
    // Every page of the workspace: an open connection can be brought back and connected again from any of them.
    const context = {
      active:
        signedIn &&
        ["computers", "sessions", "assist", "activity", "settings"].includes(
          page,
        ),
    };
    viewContext.current = context;
    return () => {
      context.active = false;
    };
  }, [page, signedIn]);
  useEffect(() => {
    const context = viewContext.current;
    if (!context.active || recoveryAttempted.current) return;
    recoveryAttempted.current = true;
    const previous = readView();
    if (!previous) return;
    void resolveViewRequest(
      api<ViewGrant>(`sessions/${previous.id}/resume`, {}),
      () => context.active,
      (grant) =>
        setView({
          grant,
          name: previous.name,
          machineId: previous.machineId,
          displayId: previous.displayId,
        }),
      (unused) => api(`sessions/${unused.id}/stop`, {}),
    ).catch(() => forgetView());
  }, [page, signedIn]);
  const workspaceOpen =
    signedIn && page !== "home" && page !== "support" && page !== "security";
  useSlidingPill(navRow, `${workspaceOpen} ${page}`);
  useSlidingPill(
    chipRow,
    `${workspaceOpen} ${page} ${filter} ${machines?.length === 0}`,
  );
  const entryVisible =
    !supportToken &&
    (Boolean(invite || recoverToken || verifyToken || loginToken) ||
      page === "signin" ||
      (!signedIn &&
        [
          "computers",
          "sessions",
          "assist",
          "activity",
          "settings",
          "notice",
        ].includes(page)));
  useEffect(() => {
    if (!publicMenuOpen) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPublicMenuOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [publicMenuOpen]);
  useEffect(() => {
    let disposed = false;
    if (signedIn)
      void api<{ enabled: boolean; controlEnabled?: boolean }>("media/config")
        .then((data) => {
          if (!disposed) {
            setMediaEnabled(data.enabled);
            setControlEnabled(data.controlEnabled === true);
          }
        })
        .catch(() => {
          if (!disposed) {
            setMediaEnabled(false);
            setControlEnabled(false);
          }
        });
    else {
      setMediaEnabled(false);
      setControlEnabled(false);
      setView(null);
    }
    return () => {
      disposed = true;
    };
  }, [signedIn]);

  // Moves the viewer to another display. Each display is approved on its own, so this ends the current session and
  // asks for a new one on that display; the person at the computer is asked again unless their own policy allows it.
  async function switchDisplay(displayId: string) {
    if (!view?.machineId || displayId === view.displayId) return;
    const machine = machines?.find((entry) => entry.id === view.machineId);
    if (!machine) return;
    connecting.current?.abort();
    saveViewPreferences(machine.id, {
      displays: displayId === ALL_DISPLAYS ? "all" : "one",
    });
    const capability = view.grant.capability ?? "desktop:view";
    // Between the two streams the viewer keeps the last picture on screen, never the computer list or black.
    setSwitching({
      machineId: machine.id,
      name: machine.name,
      label: displayChoiceName(displayId, machine.displays ?? []),
    });
    try {
      try {
        await api(`sessions/${view.grant.id}/stop`, {});
      } catch {
        // Already ended; a new one can still be requested.
      }
      setView(null);
      await testVideo(machine, capability, displayId);
    } finally {
      setSwitching(null);
    }
  }
  // From watching to controlling a computer whose owner already allowed both.
  async function takeControl() {
    const machine = machines?.find((entry) => entry.id === view?.machineId);
    if (!view || !machine) return;
    const { displayId } = view;
    connecting.current?.abort();
    setSwitching({ machineId: machine.id, name: machine.name });
    try {
      await api(`sessions/${view.grant.id}/stop`, {}).catch(() => {});
      forgetView();
      setView(null);
      if (displayId && displayId !== ALL_DISPLAYS)
        await testVideo(machine, "desktop:control", displayId);
      else await connect(machine, undefined, view.grant.id);
    } finally {
      setSwitching(null);
    }
  }
  // The same computer, display and access once more, after the connection ended.
  async function reconnectView() {
    if (view?.shared) {
      const { shared, name } = view;
      await resolveViewRequest(
        api<ViewGrant>(`relationships/${shared.id}/sessions`, {
          capability: shared.capability,
          ...(await namedBrowser()),
        }),
        // Leaving the page or closing the ended session withdraws the request.
        () => viewNow.current === view,
        (grant) => setView({ grant, name, shared }),
        (unused) => api(`sessions/${unused.id}/stop`, {}),
      );
      return;
    }
    const machine = machines?.find((entry) => entry.id === view?.machineId);
    if (!view || !machine) return;
    const { displayId } = view;
    const capability = view.grant.capability ?? "desktop:view";
    connecting.current?.abort();
    setSwitching({ machineId: machine.id, name: machine.name });
    try {
      // The computer may be locked by now; Connect finds the way in.
      if (
        capability === "desktop:control" &&
        (!displayId || displayId === ALL_DISPLAYS)
      ) {
        forgetView();
        setView(null);
        await connect(machine, undefined, view.grant.id);
      } else {
        setView(null);
        await testVideo(machine, capability, displayId);
      }
    } finally {
      setSwitching(null);
    }
  }
  const [switching, setSwitching] = useState<{
    machineId: string;
    name: string;
    // The display it moves to; without one it connects again.
    label?: string;
  } | null>(null);

  function openSignIn(
    machine: Machine,
    endedDesktop?: string,
    startWith?: "terminal" | "files" | "check",
    goOn?: ViewerPlace,
  ) {
    if (
      machine.revokedAt ||
      stale ||
      busy ||
      (view && view.grant.id !== endedDesktop) ||
      signInContext.current
    )
      return false;
    cancelRestart();
    // A delayed ordinary-view resume cannot coexist with this
    // separate privileged request context.
    viewContext.current.active = false;
    viewContext.current = { active: true };
    forgetView();
    const context = {
      machineId: machine.id,
      name: machine.name,
      abort: new AbortController(),
      startWith,
      goOn,
    };
    signInContext.current = context;
    setSignInView(context);
    if (endedDesktop) {
      setView(null);
      setMinimized(false);
    }
    return true;
  }

  // ADR 0097: somebody else's computer, the owner's way. The computer decides whether this browser may.
  async function administer(machine: Administered): Promise<string | null> {
    if (view || stale || signInContext.current)
      return "End the other connection first.";
    connecting.current?.abort();
    const attempt = new AbortController();
    connecting.current = attempt;
    const state = await api<unknown>(
      `machines/${machine.id}/signin-authority`,
      undefined,
      AbortSignal.any([attempt.signal, AbortSignal.timeout(3000)]),
    )
      .then((raw) => signinAuthorityState.safeParse(raw))
      // Not approved there yet: the page that opens says how.
      .catch(() => null);
    if (attempt.signal.aborted) return null;
    if (state?.success) {
      if (state.data.ownerFirst)
        return "The owner is connected. Try again later.";
      if (state.data.state === "other-user")
        return "Someone else is signed in on that computer.";
      if (!state.data.connectable)
        await wakeSignIn(
          machine.id,
          AbortSignal.any([attempt.signal, AbortSignal.timeout(20_000)]),
        );
    }
    if (attempt.signal.aborted || viewNow.current || signInContext.current)
      return null;
    cancelRestart();
    viewContext.current.active = false;
    viewContext.current = { active: true };
    forgetView();
    const context = {
      machineId: machine.id,
      name: machine.name,
      identityKey: machine.identityKey,
      abort: new AbortController(),
    };
    signInContext.current = context;
    setSignInView(context);
    return null;
  }

  // Going from one computer to another: one question, then the open one ends and the other opens.
  const [next, setNext] = useState<{
    machine: Machine;
    startWith: "terminal" | "files" | "check" | undefined;
    from: string;
    agreed: boolean;
  } | null>(null);
  // ADR 0120: open on another of this person's devices; one press ends it there and goes on here.
  const [elsewhere, setElsewhere] = useState<{
    machine: Machine;
    startWith: "terminal" | "files" | "check" | undefined;
    place: ViewerPlace;
  } | null>(null);
  async function goOnHere() {
    if (!elsewhere) return;
    const { machine, startWith } = elsewhere;
    setElsewhere(null);
    // Where it is now; the question may have stood for a while.
    const now = await api<unknown>(
      `machines/${machine.id}/signin-authority`,
      undefined,
      AbortSignal.timeout(3000),
    )
      .then((raw) => signinAuthorityState.safeParse(raw))
      .catch(() => null);
    const place = now?.data?.elsewhere?.place ?? elsewhere.place;
    if (place.display !== undefined)
      saveViewPreferences(
        machine.id,
        place.display === "all"
          ? { displays: "all" }
          : { displays: "one", display: place.display },
      );
    const tool = place.tool;
    openSignIn(
      machine,
      undefined,
      startWith ??
        (tool === "picture" || tool === "picture-files" ? undefined : tool),
      place,
    );
  }
  function endOpen() {
    connecting.current?.abort();
    closeSignIn();
    setView(null);
    setMinimized(false);
  }
  useEffect(() => {
    // Not before the open one is gone: only one connection is ever open.
    if (!next?.agreed || view || signInView) return;
    setNext(null);
    void connect(next.machine, next.startWith);
  }, [next, view, signInView]);

  async function openSignInFromDesktop(machine: Machine, session: string) {
    const pageContext = viewContext.current;
    connecting.current?.abort();
    const attempt = new AbortController();
    connecting.current = attempt;
    const ready = await wakeSignIn(
      machine.id,
      AbortSignal.any([attempt.signal, AbortSignal.timeout(25_000)]),
    );
    return (
      ready &&
      pageContext.active &&
      !attempt.signal.aborted &&
      openSignIn(machine, session)
    );
  }

  function answerPrompt(machineId: string) {
    const machine = machines?.find((item) => item.id === machineId);
    if (machine) void connect(machine);
    else setError("That computer is no longer in your account.");
  }
  // From a phone's alert. Only a prompt that still waits opens a connection; the link by itself opens nothing.
  // It waits for the devices and for what this site allows: without those, Connect would pick the wrong way in.
  const ready = signedIn && mediaEnabled && machines !== null;
  useEffect(() => {
    if (!asked || !ready) return;
    setAsked(null);
    window.history.replaceState(null, "", "#computers");
    api<{ prompts: Prompt[] }>("notifications")
      .then(({ prompts }) => {
        const prompt = prompts.find((item) => item.id === asked);
        if (prompt) answerPrompt(prompt.machineId);
        else setError("That question was answered or has closed.");
      })
      .catch(() => setError("Could not open that prompt. Please try again."));
  }, [ready, asked]);

  // A shortcut to one device: once signed in, it opens the way Connect does, or shows why it cannot.
  useEffect(() => {
    if (!ready || !deviceWaiting()) return;
    const id = takeDevice();
    if (!id) return;
    const machine = machines.find((item) => item.id === id);
    const opening = openingFor(machine, stale);
    if (!machine || opening.kind === "gone") {
      setError(
        "That shortcut’s device isn’t in your account anymore, or you no longer have access to it.",
      );
      return;
    }
    // Beside the list the details stay in view; on a phone they would cover what opens.
    if (
      opening.kind === "show" ||
      window.matchMedia("(min-width: 1101px)").matches
    )
      setSelected(id);
    if (opening.kind === "connect") void connect(machine);
  }, [ready, deviceAsked]);
  // An installed app opened from a shortcut keeps its window and goes to the device (Chrome and Edge).
  useEffect(() => {
    const queue = (
      window as {
        launchQueue?: {
          setConsumer: (take: (launch: { targetURL?: string }) => void) => void;
        };
      }
    ).launchQueue;
    queue?.setConsumer(({ targetURL }) => {
      if (!targetURL) return;
      const target = new URL(targetURL);
      if (
        target.origin === window.location.origin &&
        deviceFromHash(target.hash)
      )
        window.location.hash = target.hash;
    });
  }, []);

  /**
   * The one Connect action (review R02): the person picks a computer, Beacon picks the way in. At the Windows lock or
   * sign-in screen it brings the password prompt up if needed and opens the sign-in view, which continues to the
   * desktop after signing in; otherwise it opens the desktop.
   */
  async function connect(
    machine: Machine,
    startWith?: "terminal" | "files" | "check",
    // The session this one takes over from, which has ended.
    endedDesktop?: string,
  ) {
    const open = viewNow.current ?? signInContext.current;
    if (!endedDesktop && open) {
      if (open.machineId === machine.id) setMinimized(false);
      else setNext({ machine, startWith, from: open.name, agreed: false });
      return;
    }
    // One way in at a time: a second Connect while a password prompt is being brought up replaces the first, and a
    // wake that finishes after the person moved on opens nothing.
    connecting.current?.abort();
    const attempt = new AbortController();
    connecting.current = attempt;
    if (controlEnabled && machine.accessMode === "trusted") {
      const state = await api<unknown>(
        `machines/${machine.id}/signin-authority`,
        undefined,
        AbortSignal.any([attempt.signal, AbortSignal.timeout(3000)]),
      )
        .then((raw) => signinAuthorityState.safeParse(raw))
        .catch(() => null);
      if (attempt.signal.aborted) return;
      // One path (ADR 0068): the lock screen, the password prompt and an unlocked desktop all use the same connection
      // when the computer offers it (continuity on). Without continuity a signed-in computer uses its desktop helper.
      // Someone other than the owner is signed in at the computer: nothing of the owner's to connect to now.
      if (state?.success && state.data.state === "other-user") {
        setError(
          `Someone else is signed in on ${machine.name}. Try again once they sign out or lock it.`,
        );
        return;
      }
      if (state?.success && state.data.elsewhere) {
        setElsewhere({
          machine,
          startWith,
          place: state.data.elsewhere.place ?? { tool: "picture" },
        });
        return;
      }
      const signedIn = state?.success && state.data.state === "signed-in";
      const signIn =
        state?.success &&
        state.data.enabled &&
        (state.data.connectable || state.data.wakeable);
      if (signIn) {
        if (!state?.data?.connectable) {
          setError("");
          setBusy(true);
          const ready = await wakeSignIn(
            machine.id,
            AbortSignal.any([
              attempt.signal,
              AbortSignal.timeout(signedIn ? 20_000 : 25_000),
            ]),
          ).finally(() => setBusy(false));
          if (attempt.signal.aborted || connecting.current !== attempt) return;
          if (!ready && !signedIn) {
            setError(
              `${machine.name} is at the Windows lock screen, but its password prompt did not come up. Try Connect again.`,
            );
            return;
          }
          if (ready) {
            openSignIn(machine, endedDesktop, startWith);
            return;
          }
          // One connection throughout: no second (desktop helper) connection to fall back to; say what happened.
          if (state?.data?.continuity) {
            setError(
              `${machine.name} did not answer in time. Check that Beacon Remote is running there, then try Connect again.`,
            );
            return;
          }
        } else {
          openSignIn(machine, endedDesktop, startWith);
          return;
        }
      }
      // One connection throughout: a trusted computer is reached only through it.
      if (state?.success && state.data.continuity && state.data.enabled) {
        // It may still be starting (just switched on, or restarting): the services answer some 15 seconds after
        // Windows starts, so wait for them instead of asking the person to try again. Another Connect replaces this.
        setError("");
        setAwaited(machine.id);
        const ready = await wakeSignIn(
          machine.id,
          attempt.signal,
          STARTING_MS,
          STARTING_MS,
        ).finally(() =>
          setAwaited((current) => (current === machine.id ? null : current)),
        );
        if (attempt.signal.aborted || connecting.current !== attempt) return;
        if (ready) {
          openSignIn(machine, endedDesktop, startWith);
          return;
        }
        setError(
          `${machine.name} is not reachable right now. Check that it is on and online, then try Connect again.`,
        );
        return;
      }
    }
    if (startWith) {
      setError(
        `${startWith === "files" ? "Files without the picture need" : startWith === "check" ? "A check needs" : "A terminal needs"} unattended access. Turn it on in Beacon Remote on ${machine.name}.`,
      );
      return;
    }
    // Nobody can share a locked screen from here: only unattended access reaches the Windows sign-in screen.
    if (machine.bootState === "locked" || machine.bootState === "signed-out") {
      setError(
        `${machine.name} is ${machine.bootState === "locked" ? "locked" : "signed out"}. Sign in there, or turn on unattended access.`,
      );
      return;
    }
    await testVideo(
      machine,
      controlEnabled ? "desktop:control" : "desktop:view",
      opensWithAllDisplays(machine) ? ALL_DISPLAYS : undefined,
    );
  }

  /**
   * One click for an asleep or switched-off computer (ADR 0042): another of the owner's devices on its network sends
   * the wake signal, then this waits until the computer is reachable (its desktop, or the Windows sign-in screen)
   * and connects the usual way. Gives up after two minutes with a plain reason.
   */
  async function wakeAndConnect(machine: Machine) {
    connecting.current?.abort();
    const attempt = new AbortController();
    connecting.current = attempt;
    setError("");
    setWaking(machine.id);
    try {
      const woken = await api<{ via: string | null }>(
        `machines/${machine.id}/wake`,
        {},
        attempt.signal,
      );
      const deadline = Date.now() + 120_000;
      while (Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 3000));
        if (attempt.signal.aborted) return;
        const { machines: latest } = await api<{ machines: Machine[] }>(
          "machines",
          undefined,
          attempt.signal,
        ).catch(() => ({ machines: [] as Machine[] }));
        const now = latest.find((entry) => entry.id === machine.id);
        if (!now || now.revokedAt) return;
        if (
          now.online ||
          now.bootState === "locked" ||
          now.bootState === "signed-out"
        ) {
          setMachines(latest);
          setWaking(null);
          if (connecting.current === attempt) await connect(now);
          return;
        }
      }
      setError(
        woken.via === null
          ? `${machine.name} did not answer. It may be off or have no internet.`
          : `${machine.name} did not wake. Its network card may not be set to wake on a magic packet, or it is on Wi-Fi only.`,
      );
    } catch {
      if (!attempt.signal.aborted)
        setError(`Could not wake ${machine.name}. Try again in a moment.`);
    } finally {
      setWaking((current) => (current === machine.id ? null : current));
    }
  }

  async function testVideo(
    machine: Machine,
    capability: "desktop:view" | "desktop:control" = "desktop:view",
    displayId?: string,
  ) {
    connecting.current?.abort();
    if (signInContext.current) {
      setError("End the open session first.");
      return;
    }
    cancelRestart();
    const context = viewContext.current;
    if (!context.active) return;
    setBusy(true);
    setError("");
    try {
      await resolveViewRequest(
        api<ViewGrant>(`machines/${machine.id}/sessions`, {
          source: "desktop",
          capability,
          ...(displayId ? { displayId } : {}),
          ...(await namedBrowser()),
        }),
        () => context.active,
        (grant) =>
          setView({
            grant,
            name: machine.name,
            machineId: machine.id,
            displayId,
          }),
        (unused) => api(`sessions/${unused.id}/stop`, {}),
      );
    } catch (failure) {
      if (context.active)
        setError(
          failure instanceof ApiError && failure.status === 409
            ? "Already in use. End that session first."
            : `${machine.name} is not reachable right now. Check that it is on and online.`,
        );
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    let disposed = false;
    let pending = false;
    let turn = 0;
    async function refresh() {
      if (pending) return;
      pending = true;
      const epoch = assistEpoch.current;
      try {
        if (
          !knownSignedIn.current &&
          !(await api<{ signedIn: boolean }>("signed-in")).signedIn
        )
          throw new ApiError(401);
        const data = await api<{ machines: Machine[] }>("machines");
        if (!disposed && epoch === assistEpoch.current) {
          setMachines(data.machines);
          setStale(false);
          setFirstAnswer("came");
        }
      } catch (failure) {
        if (!disposed && epoch === assistEpoch.current) {
          setStale(true);
          setFirstAnswer((current) =>
            current === "came" || failure instanceof ApiError
              ? "came"
              : "missing",
          );
          if (
            failure instanceof Error &&
            failure.message === "Please sign in."
          ) {
            viewContext.current.active = false;
            setView(null);
            setMachines(null);
            if (knownSignedIn.current) assistEpoch.current++;
            knownSignedIn.current = false;
            closeSignIn();
          }
        }
      } finally {
        pending = false;
      }
    }
    void refresh();
    const timer = setInterval(() => {
      setClock(Date.now());
      // Signed out there is little to ask for.
      if (knownSignedIn.current || turn++ % 6 === 5 || !answered.current)
        void refresh();
    }, 5000);
    // Back in front, or back on a network: at once, not at the next turn.
    const now = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("online", now);
    document.addEventListener("visibilitychange", now);
    return () => {
      disposed = true;
      window.removeEventListener("online", now);
      document.removeEventListener("visibilitychange", now);
      clearInterval(timer);
    };
  }, []);

  async function signIn(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const epoch = assistEpoch.current;
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError("");
    try {
      if (invite) {
        await api("account/setup", {
          token: invite,
          email: form.get("email"),
          password: form.get("password"),
        });
        if (epoch !== assistEpoch.current) return;
        setInvite(null);
      }
      const response = await api<{
        ok?: true;
        mfaRequired?: true;
        challenge?: string;
      }>("login", {
        email: form.get("email"),
        password: form.get("password"),
      });
      if (epoch !== assistEpoch.current) return;
      if (response.mfaRequired && response.challenge) {
        setChallenge(response.challenge);
        return;
      }
      await finishSignIn(epoch);
    } catch (failure) {
      if (epoch !== assistEpoch.current) return;
      setUnconfirmed(failure instanceof ApiError && failure.status === 403);
      setError(
        failure instanceof ApiError &&
          (failure.status === 429 || failure.status === 422)
          ? failure.message
          : failure instanceof ApiError && failure.status === 403
            ? "Confirm your email first. We sent you a link."
            : invite
              ? "That did not work. Check your details and invitation."
              : "Sign-in failed. Check your details and try again.",
      );
    } finally {
      setBusy(false);
    }
  }

  async function recoverPassword(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const epoch = assistEpoch.current;
    const password = String(
      new FormData(event.currentTarget).get("password") ?? "",
    );
    setBusy(true);
    setError("");
    try {
      await api("account/recover", { token: recoverToken, password });
      if (epoch !== assistEpoch.current) return;
      setRecoverToken(null);
      setRecovered(true);
    } catch (failure) {
      if (epoch !== assistEpoch.current) return;
      if (failure instanceof ApiError && failure.status === 422)
        return setError(failure.message);
      setError("That link expired or was used. Ask for a new one.");
    } finally {
      setBusy(false);
    }
  }

  async function finishSignIn(epoch = assistEpoch.current) {
    if (epoch !== assistEpoch.current) return;
    const result = await api<{ machines: Machine[] }>("machines");
    if (epoch !== assistEpoch.current) return;
    assistEpoch.current++;
    setMachines(result.machines);
    setStale(false);
    window.location.hash = [
      "computers",
      "sessions",
      "assist",
      "activity",
      "settings",
    ].includes(page)
      ? page
      : "computers";
  }

  // After a passkey, an emailed link or a password: signed in, or a code is still needed.
  async function signedInWith(result: SignedIn) {
    setLoginToken(null);
    setGoogleNote("");
    setError("");
    if (result.mfaRequired && result.challenge) setChallenge(result.challenge);
    else await finishSignIn();
  }

  async function submitCode(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const epoch = assistEpoch.current;
    const code = String(new FormData(event.currentTarget).get("code") ?? "");
    setBusy(true);
    setError("");
    try {
      await api("login/mfa", { challenge, code });
      if (epoch !== assistEpoch.current) return;
      setChallenge(null);
      await finishSignIn(epoch);
    } catch {
      if (epoch !== assistEpoch.current) return;
      setError("That code did not work. Try again, or use a recovery code.");
    } finally {
      setBusy(false);
    }
  }

  async function paired(id: string | null) {
    pairingRefresh.current?.abort();
    const controller = new AbortController();
    pairingRefresh.current = controller;
    try {
      const result = await api<{ machines: Machine[] }>(
        "machines",
        undefined,
        controller.signal,
      );
      if (controller.signal.aborted) return;
      setMachines(result.machines);
      // Below 1100px the inspector is a modal sheet; it would cover the
      // pairing confirmation, so only open it beside the list.
      if (
        id &&
        window.matchMedia("(min-width: 1101px)").matches &&
        result.machines.some((machine) => machine.id === id)
      )
        setSelected(id);
    } catch {
      if (!controller.signal.aborted)
        setError("Added. Refresh the page to see it.");
    }
  }

  /** Takes removed computers off the list: one, or all of them. */
  async function clearRemoved(id?: string) {
    setBusy(true);
    setError("");
    try {
      await api("machines/clear-removed", id ? { id } : {});
      setSelected(null);
      setFilter("all");
      const result = await api<{ machines: Machine[] }>("machines");
      setMachines(result.machines);
    } catch {
      setError("Could not clear the list. Try again.");
    } finally {
      setBusy(false);
    }
  }

  async function revoke(id: string) {
    setBusy(true);
    setError("");
    try {
      await api(`machines/${id}/revoke`, {});
      const result = await api<{ machines: Machine[] }>("machines");
      setMachines(result.machines);
    } catch {
      setError("Could not remove this device.");
      throw new Error("Could not remove this device.");
    } finally {
      setBusy(false);
    }
  }

  async function logout() {
    assistEpoch.current++;
    connecting.current?.abort();
    closeSignIn();
    cancelRestart();
    try {
      await api("logout", {});
      forgetView();
      viewContext.current.active = false;
      setView(null);
      setMachines(null);
      setPairOpen(false);
    } catch {
      setError("Could not sign out. Please try again.");
    }
  }

  // A kept group or tag that no device has any more filters nothing: the list would look empty for no visible reason.
  const choice = (machines ?? []).some(
    (machine) =>
      !machine.revokedAt &&
      !machine.temporary &&
      inChoice(machine, groupFilter),
  )
    ? groupFilter
    : "";
  const visibleMachines = favouritesFirst(
    (machines ?? [])
      .filter(
        (machine) =>
          // Temporary support computers live in Assist, not in the everyday list.
          !machine.temporary &&
          matchesSearch(machine, search.trim()) &&
          inChoice(machine, choice) &&
          // Revoked computers stay out of the everyday list; they have their own filter.
          (filter === "all"
            ? !machine.revokedAt
            : (machine.revokedAt
                ? "revoked"
                : !stale && machine.online
                  ? "online"
                  : "offline") === filter),
      )
      // What can be used right now comes first; the rest keeps its order.
      .sort(
        (one, other) =>
          Number(!stale && other.online) - Number(!stale && one.online),
      ),
  );
  const tags = tagsInUse(
    (machines ?? []).filter(
      (machine) => !machine.revokedAt && !machine.temporary,
    ),
  );
  const groups = [
    ...new Set(
      (machines ?? [])
        .filter((machine) => !machine.revokedAt && machine.group)
        .map((machine) => machine.group as string),
    ),
  ].sort((a, b) => a.localeCompare(b));
  const statusCounts = {
    all: (machines ?? []).filter(
      (machine) => !machine.temporary && !machine.revokedAt,
    ).length,
    online: (machines ?? []).filter(
      (machine) =>
        !machine.temporary && !machine.revokedAt && !stale && machine.online,
    ).length,
    offline: (machines ?? []).filter(
      (machine) =>
        !machine.temporary && !machine.revokedAt && (stale || !machine.online),
    ).length,
    revoked: (machines ?? []).filter(
      (machine) => !machine.temporary && machine.revokedAt,
    ).length,
  };
  const activeCount = (machines ?? []).filter(
    (machine) => !machine.revokedAt,
  ).length;
  const onlineCount = (machines ?? []).filter(
    (machine) => !machine.revokedAt && machine.online,
  ).length;
  const open = view ?? signInView;
  const viewHost =
    view && machines?.find((machine) => machine.id === view.machineId);
  const canOpenSignInFromDesktop =
    !signInView &&
    !stale &&
    !busy &&
    controlEnabled &&
    view?.grant.source === "desktop" &&
    view.grant.capability === "desktop:control" &&
    view.grant.approval === "policy" &&
    viewHost &&
    !viewHost.revokedAt &&
    !viewHost.uninstallPending &&
    !viewHost.uninstalledAt &&
    viewHost.accessMode === "trusted" &&
    viewHost.allowControl &&
    (viewHost.bootState === "locked" || viewHost.bootState === "signed-out");

  const methodsShown =
    !invite &&
    !recoverToken &&
    !challenge &&
    !usePassword &&
    entryConfig.state === "ready";
  return (
    <main
      className={workspaceOpen ? "app-shell" : "public-shell"}
      data-page={page}
    >
      <Contact signedIn={signedIn} />
      {workspaceOpen ? (
        <header className="workspace-topbar">
          <Brand />
          <nav
            className="workspace-nav slides"
            ref={navRow}
            aria-label="Workspace"
          >
            {workspaceItems.map((item) => (
              <a
                key={item.page}
                className="workspace-nav-link"
                href={`#${item.page}`}
                aria-current={page === item.page ? "page" : undefined}
              >
                <WorkspaceIcon name={item.page} />
                <span>{item.label}</span>
              </a>
            ))}
          </nav>
          <div className="header-end">
            <ThemePicker theme={theme} onChange={setTheme} />
            <Notifications onAnswer={answerPrompt} />
            <AccountMenu page={page} onSignOut={() => void logout()} />
          </div>
        </header>
      ) : (
        <header>
          <Brand />
          <nav
            id="public-nav"
            className={publicMenuOpen ? "public-nav open" : "public-nav"}
            aria-label="Public navigation"
            onClick={() => setPublicMenuOpen(false)}
          >
            <a href="#downloads">Download</a>
            <a href="#support">Support</a>
            <a href="#security">Security</a>
          </nav>
          <div className="header-end">
            <ThemePicker theme={theme} onChange={setTheme} />
            <a
              className="button header-workspace"
              href={signedIn ? "#computers" : "#signin"}
            >
              {signedIn ? "My devices" : "Sign in"}
            </a>
            <button
              className="public-menu-toggle"
              aria-label={publicMenuOpen ? "Close menu" : "Open menu"}
              aria-expanded={publicMenuOpen}
              aria-controls="public-nav"
              onClick={() => setPublicMenuOpen(!publicMenuOpen)}
            >
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.8"
                strokeLinecap="round"
              >
                <path
                  d={
                    publicMenuOpen ? "M5 5l14 14M19 5L5 19" : "M4 8h16M4 16h16"
                  }
                />
              </svg>
            </button>
          </div>
        </header>
      )}
      {supportToken ? (
        <SupportInvite token={supportToken} />
      ) : !invite &&
        !recoverToken &&
        !verifyToken &&
        !loginToken &&
        page !== "signin" &&
        !(
          [
            "computers",
            "sessions",
            "assist",
            "activity",
            "settings",
            "notice",
          ].includes(page) && !signedIn
        ) &&
        page !== "computers" ? (
        page === "sessions" ? (
          <SessionHistory />
        ) : page === "assist" ? (
          <>
            <AssistPanel
              onAdminister={administer}
              sessionActive={view !== null || signInView !== null}
              onClaimed={(grant, name, shared) => {
                if (
                  assistEpoch.current !== assistGeneration ||
                  window.location.hash !== "#assist" ||
                  !signedIn
                ) {
                  return false;
                }
                setView({ grant, name, shared });
                return true;
              }}
            />
          </>
        ) : page === "notice" ? (
          <NoticePage key={noticeFromHash()} id={noticeFromHash() ?? ""} />
        ) : page === "settings" || page === "activity" ? (
          <AccountPanels
            activity={page === "activity"}
            theme={theme}
            onTheme={setTheme}
          />
        ) : (
          <ProductPage page={page} signedIn={signedIn} />
        )
      ) : firstAnswer !== "came" &&
        machines === null &&
        page !== "signin" &&
        !entry &&
        !invite &&
        !recoverToken &&
        !verifyToken &&
        !loginToken &&
        !challenge &&
        !googleNote ? (
        <section className="starting-up" aria-busy={firstAnswer === "awaited"}>
          <Character
            tone="blue"
            mood={firstAnswer === "missing" ? "asleep" : "awake"}
          />
          <p role="status">
            {firstAnswer === "awaited" ? (
              <span className="starting-late">Opening your devices…</span>
            ) : online ? (
              "Can’t reach Beacon Remote. Trying again…"
            ) : (
              "You’re offline."
            )}
          </p>
        </section>
      ) : page === "signin" ||
        entry ||
        machines === null ||
        invite ||
        recoverToken ||
        verifyToken ||
        loginToken ? (
        <section className="login" aria-busy={busy}>
          <LiveCharacter worried={Boolean(error)} className="login-char" />
          {error && (
            <p id="entry-error" className="error" role="alert">
              {error}
            </p>
          )}
          {googleNote && !error && (
            <p className="notice warn" role="status">
              {googleNote}
            </p>
          )}
          {loginToken ? (
            <EmailedLink
              token={loginToken}
              onSignedIn={signedInWith}
              onBack={() => {
                setLoginToken(null);
                window.location.hash = "signin";
              }}
            />
          ) : verifyToken ? (
            <VerifyEmail
              token={verifyToken}
              onDone={() => {
                if (assistEpoch.current !== assistGeneration) return;
                setVerifyToken(null);
                void finishSignIn(assistGeneration).catch(() => undefined);
              }}
            />
          ) : entry === "signup" ? (
            <SignupForm
              onSignIn={() => setEntry(null)}
              closed={entryConfig.state === "ready" && !entryConfig.open}
            />
          ) : entry === "forgot" ? (
            <ForgotForm
              onSignIn={() => setEntry(null)}
              closed={
                entryConfig.state === "ready" && !entryConfig.emailRecovery
              }
            />
          ) : null}
          {!verifyToken && !loginToken && !entry && (
            <>
              {!methodsShown && (
                <h1>
                  {recoverToken
                    ? "New password"
                    : invite
                      ? "Create account"
                      : challenge
                        ? "Enter your code"
                        : "Sign in"}
                </h1>
              )}
              {pairRequest && !recoverToken && !recovered && !invite && (
                <p>Sign in to add your devices.</p>
              )}
              {(recoverToken || recovered || invite) && (
                <p>
                  {recoverToken
                    ? "This link works once and expires in 30 minutes."
                    : recovered
                      ? "Password changed. Other browsers were signed out."
                      : "Use at least 8 characters."}
                </p>
              )}
              {recoverToken ? (
                <form key="recover" onSubmit={recoverPassword}>
                  <label>
                    New password
                    <input
                      name="password"
                      placeholder="8 characters or more"
                      type="password"
                      autoComplete="new-password"
                      minLength={8}
                      maxLength={512}
                      required
                      autoFocus
                    />
                  </label>
                  <button disabled={busy}>
                    {busy ? "Saving…" : "Save password"}
                  </button>
                </form>
              ) : challenge ? (
                <form key="mfa-code" onSubmit={submitCode}>
                  <label>
                    Authenticator or recovery code
                    <input
                      name="code"
                      autoComplete="one-time-code"
                      autoFocus
                      required
                    />
                  </label>
                  <button disabled={busy}>
                    {busy ? "Verifying…" : "Verify"}
                  </button>
                  <button
                    type="button"
                    className="secondary"
                    onClick={() => {
                      setChallenge(null);
                      setError("");
                    }}
                  >
                    Back
                  </button>
                </form>
              ) : !invite && !usePassword && entryConfig.state === "ready" ? (
                <SignInMethods
                  config={entryConfig}
                  onSignedIn={signedInWith}
                  onPassword={() => setUsePassword(true)}
                />
              ) : (
                <form key="password" onSubmit={signIn}>
                  <label>
                    Email address
                    <input
                      name="email"
                      type="email"
                      autoComplete="username"
                      required
                    />
                  </label>
                  <label htmlFor="password">Password</label>
                  <span className="password-field">
                    <input
                      id="password"
                      name="password"
                      type={showPassword ? "text" : "password"}
                      autoComplete={
                        invite ? "new-password" : "current-password"
                      }
                      minLength={invite ? 8 : undefined}
                      maxLength={512}
                      required
                    />
                    <button
                      type="button"
                      className="password-toggle"
                      aria-label={
                        showPassword ? "Hide password" : "Show password"
                      }
                      aria-pressed={showPassword}
                      onClick={() => setShowPassword(!showPassword)}
                    >
                      {showPassword ? "Hide" : "Show"}
                    </button>
                  </span>
                  <button disabled={busy}>
                    {busy
                      ? "Signing in…"
                      : invite
                        ? "Create account"
                        : "Sign in"}
                  </button>
                </form>
              )}
              {unconfirmed && entryConfig.open && (
                <p className="note">
                  <button
                    type="button"
                    className="secondary"
                    onClick={() => setEntry("signup")}
                  >
                    Resend confirmation link
                  </button>
                </p>
              )}
              {entryConfig.state === "unavailable" ? (
                <p className="note" role="alert">
                  Couldn’t load the other ways to sign in.{" "}
                  <button className="link-button" onClick={entryConfig.retry}>
                    Try again
                  </button>
                </p>
              ) : methodsShown ? (
                !entryConfig.open && (
                  <p className="note">Accounts are by invitation.</p>
                )
              ) : (
                !invite &&
                !recoverToken &&
                !challenge &&
                entryConfig.state === "ready" && (
                  <div className="note login-links">
                    <button
                      type="button"
                      className="link-button"
                      onClick={() => {
                        setUsePassword(false);
                        setError("");
                      }}
                    >
                      Other ways to sign in
                    </button>
                    {entryConfig.emailRecovery && (
                      <a href="#forgot" onClick={() => setEntry("forgot")}>
                        Forgot password?
                      </a>
                    )}
                    {entryConfig.open && (
                      <span>
                        New here?{" "}
                        <a href="#signup" onClick={() => setEntry("signup")}>
                          Create account
                        </a>
                      </span>
                    )}
                  </div>
                )
              )}
            </>
          )}
        </section>
      ) : (
        <section>
          <div className="heading">
            <div>
              <h1>Devices</h1>
              <p className="workspace-summary">
                {activeCount === 0
                  ? "Nothing added yet"
                  : !stale
                    ? `${onlineCount} of ${activeCount} online`
                    : `${activeCount} ${activeCount === 1 ? "device" : "devices"}`}
              </p>
            </div>
            <button
              ref={addComputer}
              onClick={() => setPairOpen(true)}
              disabled={busy || Boolean(pairRequest)}
            >
              Add a device
            </button>
          </div>
          {restarting && (
            <div className="note restart-progress" role="status">
              <span>
                {restarting.stage === "restarting"
                  ? `Waiting for ${restarting.name} to restart…`
                  : restarting.stage === "waiting-for-windows"
                    ? `Waiting for Windows on ${restarting.name}…`
                    : restarting.stage === "sign-in-available"
                      ? `Windows sign-in is available on ${restarting.name}.`
                      : `Connecting to ${restarting.name}…`}
              </span>
              <button className="secondary" onClick={cancelRestart}>
                Cancel reconnect
              </button>
            </div>
          )}
          {stale && (
            <p role="status" className="notice warn">
              {online
                ? "Connection lost. Status may be out of date."
                : "You’re offline."}
            </p>
          )}
          {pairRequest && (
            <ApproveComputer
              key={pairRequest}
              code={pairRequest}
              onAdded={(id) => {
                clearPairRequest();
                void paired(id);
              }}
              onClose={() => {
                clearPairRequest();
                setPairRequest(null);
              }}
            />
          )}
          {pairOpen && !pairRequest && (
            <PairComputer
              onPaired={(id) => void paired(id)}
              onClose={() => {
                pairClosed.current = true;
                setPairOpen(false);
              }}
            />
          )}
          {(machines.length > 0 || !pairRequest) && (
            <div
              className={
                selected
                  ? "inventory-layout with-inspector"
                  : "inventory-layout"
              }
            >
              <div className="grid">
                <div className="inventory-tools" hidden={machines.length === 0}>
                  <input
                    type="search"
                    aria-label="Search devices"
                    placeholder="Search devices"
                    value={search}
                    onChange={(event) => {
                      setSearch(event.target.value);
                      setSelected(null);
                    }}
                  />
                  <div
                    className="filter-chips slides"
                    ref={chipRow}
                    role="group"
                    aria-label="Device status"
                  >
                    {(
                      [
                        // Active = online + offline; revoked computers are counted on their own (lab note).
                        ["all", "Active"],
                        ["online", "Online"],
                        ["offline", "Offline"],
                        ["revoked", "Removed"],
                      ] as const
                    )
                      .filter(
                        ([value]) =>
                          value !== "revoked" ||
                          statusCounts.revoked > 0 ||
                          filter === "revoked",
                      )
                      .map(([value, label]) => (
                        <button
                          key={value}
                          type="button"
                          className="chip"
                          aria-pressed={filter === value}
                          onClick={() => {
                            setFilter(value);
                            setSelected(null);
                          }}
                        >
                          {label}
                          <span>{statusCounts[value]}</span>
                        </button>
                      ))}
                  </div>
                  {filter === "revoked" && statusCounts.revoked > 0 && (
                    <button
                      type="button"
                      className="secondary"
                      disabled={busy}
                      onClick={() => void clearRemoved()}
                    >
                      Clear list
                    </button>
                  )}
                  {groups.length + tags.length > 0 && (
                    <select
                      aria-label="Group or tag"
                      value={choice}
                      onChange={(event) => {
                        setGroupFilter(event.target.value);
                        setSelected(null);
                      }}
                    >
                      <option value="">
                        {tags.length === 0
                          ? "All groups"
                          : groups.length === 0
                            ? "All tags"
                            : "All groups and tags"}
                      </option>
                      {groups.length > 0 && (
                        <optgroup label="Groups">
                          {groups.map((group) => (
                            <option key={group} value={`group:${group}`}>
                              {group}
                            </option>
                          ))}
                        </optgroup>
                      )}
                      {tags.length > 0 && (
                        <optgroup label="Tags">
                          {tags.map((tag) => (
                            <option key={tag} value={`tag:${tag}`}>
                              {tag}
                            </option>
                          ))}
                        </optgroup>
                      )}
                    </select>
                  )}
                </div>
                {machines.length === 0 && (
                  <div className="inventory-empty">
                    <Character
                      tone="blue"
                      mood="asleep"
                      className="empty-char"
                    />
                    <h2>No devices yet</h2>
                    <p>Add a Windows or Linux computer or an Android phone.</p>
                  </div>
                )}
                {machines.length > 0 && visibleMachines.length === 0 && (
                  <div className="inventory-empty">
                    <h2>No matching devices</h2>
                    <p>Try a different search or filter.</p>
                    <button
                      className="secondary"
                      onClick={() => {
                        setSearch("");
                        setFilter("all");
                        setGroupFilter("");
                      }}
                    >
                      Clear filters
                    </button>
                  </div>
                )}
                {visibleMachines.length > 0 && (
                  <div className="device-head" aria-hidden="true">
                    <span>Device</span>
                    <span>Access</span>
                    <span>Last seen</span>
                  </div>
                )}
                {visibleMachines.map((machine) => {
                  const live = machine.online && !stale && !machine.revokedAt;
                  const canView = mediaEnabled && !busy && live;
                  return (
                    <article
                      key={machine.id}
                      className={`device-row${selected === machine.id ? " is-selected" : ""}`}
                    >
                      <span
                        className={`status-dot ${live ? "online" : "offline"}`}
                        role="img"
                        aria-label={
                          machine.revokedAt
                            ? "Access revoked"
                            : stale
                              ? "Status unavailable"
                              : machine.online
                                ? "Online"
                                : "Offline"
                        }
                      >
                        <Character
                          tone={toneFor(machine.id)}
                          phone={machine.phone}
                          mood={
                            live
                              ? "awake"
                              : machine.revokedAt
                                ? "locked"
                                : "asleep"
                          }
                        />
                      </span>
                      <button
                        id={`device-${machine.id}`}
                        className="device-name secondary"
                        title={machine.name}
                        onClick={() =>
                          setSelected(
                            selected === machine.id ? null : machine.id,
                          )
                        }
                        aria-expanded={selected === machine.id}
                      >
                        {machine.favourite && (
                          <span className="device-favourite" title="Favourite">
                            ★{" "}
                          </span>
                        )}
                        {machine.name}
                        {(machine.group || (machine.tags?.length ?? 0) > 0) && (
                          <small className="device-group">
                            {[machine.group, ...(machine.tags ?? [])]
                              .filter(Boolean)
                              .join(" · ")}
                          </small>
                        )}
                      </button>
                      <span
                        className="device-access"
                        data-mode={
                          machine.revokedAt
                            ? "revoked"
                            : machine.accessMode === "trusted"
                              ? "trusted"
                              : "ask"
                        }
                      >
                        {machine.revokedAt
                          ? "Removed"
                          : machine.accessMode === "trusted"
                            ? "Trusted"
                            : "Ask first"}
                      </span>
                      <span className="device-seen">
                        {machine.revokedAt
                          ? lastSeen(machine.revokedAt)
                          : live
                            ? "Now"
                            : machine.bootState === "locked"
                              ? "Locked"
                              : machine.bootState === "signed-out"
                                ? "Sign-in needed"
                                : machine.bootState === "asleep"
                                  ? "Asleep"
                                  : machine.bootState === "off"
                                    ? "Off"
                                    : machine.bootState === "starting"
                                      ? startingLabel(machine.lastSeenAt)
                                      : machine.lastSeenAt
                                        ? lastSeen(machine.lastSeenAt)
                                        : "Never"}
                      </span>
                      {minimized &&
                      (view?.machineId === machine.id ||
                        signInView?.machineId === machine.id) ? (
                        <button
                          className="device-open"
                          onClick={() => setMinimized(false)}
                        >
                          Return
                        </button>
                      ) : live ||
                        (!machine.revokedAt &&
                          controlEnabled &&
                          machine.accessMode === "trusted" &&
                          (machine.bootState === "locked" ||
                            machine.bootState === "signed-out")) ? (
                        <button
                          className="device-open"
                          disabled={
                            awaited === machine.id ||
                            (live ? !canView : busy || stale)
                          }
                          onClick={() => {
                            // One click: the way in is chosen here (desktop, or the Windows sign-in screen when the
                            // computer is locked or signed out). Attended computers still ask the person there.
                            void connect(machine);
                          }}
                          title={
                            !mediaEnabled
                              ? "Desktop access is unavailable on this server"
                              : controlEnabled
                                ? machine.accessMode === "trusted"
                                  ? "View and control"
                                  : "View and control; requires approval on this device"
                                : "View only; requires approval on this device"
                          }
                        >
                          {awaited === machine.id ? "Waiting…" : "Connect"}
                        </button>
                      ) : !machine.revokedAt &&
                        !stale &&
                        machine.canWake &&
                        mediaEnabled ? (
                        <button
                          className="device-open"
                          disabled={busy || waking !== null}
                          onClick={() => void wakeAndConnect(machine)}
                          title="Wake it, then connect"
                        >
                          {waking === machine.id ? "Waking…" : "Wake & connect"}
                        </button>
                      ) : (
                        <span />
                      )}
                    </article>
                  );
                })}
              </div>
              {selected &&
                !signInView &&
                machines.find((machine) => machine.id === selected) && (
                  <ComputerInspector
                    key={selected}
                    stale={stale}
                    viewEnabled={mediaEnabled}
                    controlEnabled={controlEnabled}
                    requesting={busy}
                    sessionActive={view !== null || signInView !== null}
                    onRequestSignIn={() => {
                      const machine = machines.find(
                        (entry) => entry.id === selected,
                      );
                      if (machine) openSignIn(machine);
                    }}
                    onRequestView={(displayId) => {
                      void testVideo(
                        machines.find((machine) => machine.id === selected)!,
                        "desktop:view",
                        displayId,
                      );
                    }}
                    waking={waking === selected}
                    onWake={(() => {
                      const machine = machines.find(
                        (entry) => entry.id === selected,
                      );
                      return machine &&
                        !machine.online &&
                        !machine.revokedAt &&
                        !stale &&
                        machine.canWake &&
                        mediaEnabled
                        ? () => void wakeAndConnect(machine)
                        : undefined;
                    })()}
                    onRequestOnly={(what) => {
                      const machine = machines.find(
                        (entry) => entry.id === selected,
                      );
                      if (machine) void connect(machine, what);
                    }}
                    onRequestControl={(displayId) => {
                      const machine = machines.find(
                        (entry) => entry.id === selected,
                      )!;
                      // Without a chosen display, Remote is the same one Connect (desktop or sign-in screen).
                      if (displayId)
                        void testVideo(machine, "desktop:control", displayId);
                      else void connect(machine);
                    }}
                    machine={machines.find(
                      (machine) => machine.id === selected,
                    )!}
                    replacesRemoved={replacesRemoved(
                      machines.find((machine) => machine.id === selected)!,
                      machines,
                    )}
                    onRestart={
                      !view || view.machineId === selected
                        ? restartCallback(
                            machines.find(
                              (machine) => machine.id === selected,
                            )!,
                          )
                        : undefined
                    }
                    onClose={() => {
                      setSelected(null);
                      document.getElementById(`device-${selected}`)?.focus();
                    }}
                    onUpdated={async () => {
                      const result = await api<{ machines: Machine[] }>(
                        "machines",
                      );
                      setMachines(result.machines);
                    }}
                    onRevoke={() => revoke(selected)}
                    onClear={() => void clearRemoved(selected)}
                  />
                )}
            </div>
          )}
        </section>
      )}
      {/* What is open stays open on every page. */}
      {open && minimized && (
        <div className="live-pill" data-state={viewerState} role="status">
          <span className="live-pill-dot" aria-hidden="true" />
          <span className="live-pill-text">
            <strong>{open.name}</strong>
            <small>{pillStatus(viewerState, shownOnce)}</small>
          </span>
          <button
            aria-label={`Return to ${open.name}`}
            onClick={() => setMinimized(false)}
          >
            Return
          </button>
          <button
            className="live-pill-end"
            aria-label={`${viewerState === "ended" ? "Close" : "End"} ${open.name}`}
            onClick={endOpen}
          >
            {viewerState === "ended" ? "Close" : "End"}
          </button>
        </div>
      )}
      {next && !next.agreed && (
        <Dialog
          title={`Open ${next.machine.name}?`}
          titleId="switch-title"
          onClose={() => setNext(null)}
        >
          <p>
            This ends {next.from}. Anything still copying or running in its
            terminal stops.
          </p>
          <button
            type="button"
            onClick={() => {
              setNext({ ...next, agreed: true });
              endOpen();
            }}
          >
            End it and open
          </button>
        </Dialog>
      )}
      {elsewhere && (
        <Dialog
          title={`Go on with ${elsewhere.machine.name} here?`}
          titleId="go-on-title"
          onClose={() => setElsewhere(null)}
        >
          <p>
            It is open on another device and ends there. A terminal starts
            again.
          </p>
          <button type="button" onClick={() => void goOnHere()}>
            Go on here
          </button>
        </Dialog>
      )}
      {!view && switching && (
        <section
          className="live-view switching-view"
          aria-label={`${switching.name} remote viewer`}
          aria-busy="true"
        >
          <header className="viewer-toolbar">
            <div className="viewer-identity">
              <div className="viewer-identity-text">
                <strong>{switching.name}</strong>
                <span role="status">
                  {switching.label
                    ? `Switching to ${switching.label}…`
                    : "Connecting…"}
                </span>
              </div>
            </div>
          </header>
          <div className="viewer-stage fit">
            {lastFrame(switching.machineId) && (
              <img
                className="switching-still"
                src={lastFrame(switching.machineId)}
                alt=""
              />
            )}
          </div>
        </section>
      )}
      {view && (
        <LiveView
          key={view.grant.id}
          grant={view.grant}
          name={view.name}
          machineId={view.machineId}
          phone={viewHost?.phone}
          locked={viewHost?.bootState === "locked"}
          onFirstFrame={desktopShown}
          identityKey={viewHost?.identityKey}
          homeOnly={viewHost?.homeOnly}
          away={viewHost ? whyAway(viewHost) : ""}
          minimized={minimized}
          onState={setViewerState}
          onMinimize={() => {
            connecting.current?.abort();
            setMinimized(true);
          }}
          onClose={() => {
            connecting.current?.abort();
            // Closing the desktop during a sign-in bridge ends the bridge too, so Connect works again at once.
            desktopShown();
            setView(null);
            setMinimized(false);
          }}
          displays={viewHost?.displays ?? []}
          displayId={view.displayId}
          onSwitchDisplay={(id) => void switchDisplay(id)}
          onReconnect={
            viewHost && !viewHost.revokedAt ? reconnectView : undefined
          }
          onTakeControl={
            controlEnabled &&
            viewHost?.accessMode === "trusted" &&
            viewHost.allowControl
              ? () => void takeControl()
              : undefined
          }
          onOpenWindowsSignIn={
            canOpenSignInFromDesktop
              ? () => openSignInFromDesktop(viewHost, view.grant.id)
              : undefined
          }
        />
      )}
      {signInView && (
        <ApprovedBrowser
          key={signInView.machineId}
          machineId={signInView.machineId}
          name={signInView.name}
          onClose={() => closeSignIn()}
        >
          <SignInView
            machineId={signInView.machineId}
            name={signInView.name}
            identityKey={
              signInView.identityKey ??
              machines?.find((item) => item.id === signInView.machineId)
                ?.identityKey
            }
            homeOnly={
              machines?.find((item) => item.id === signInView.machineId)
                ?.homeOnly
            }
            machine={machines?.find((item) => item.id === signInView.machineId)}
            signal={signInView.abort.signal}
            startWith={signInView.startWith}
            goOn={signInView.goOn}
            minimized={minimized}
            onState={setViewerState}
            onMinimize={() => {
              connecting.current?.abort();
              setMinimized(true);
            }}
            onClose={() => {
              if (bridging.current && view) {
                void api(`sessions/${view.grant.id}/stop`, {}).catch(() => {});
                forgetView();
                setView(null);
              }
              closeSignIn();
            }}
            onDesktop={(grant, transfer) => {
              if (
                signInContext.current !== signInView ||
                signInView.abort.signal.aborted ||
                view !== null
              )
                return false;
              transfer();
              setView({
                grant,
                name: signInView.name,
                machineId: signInView.machineId,
              });
              bridging.current = true;
              bridgeTimer.current = setTimeout(desktopShown, 15_000);
              return true;
            }}
            onSignedIn={() => {
              const context = signInView;
              void desktopAfterSignIn(context.machineId, context.abort.signal)
                .then((grant) => {
                  if (
                    signInContext.current !== context ||
                    context.abort.signal.aborted
                  ) {
                    void api(`sessions/${grant.id}/stop`, {}).catch(() => {});
                    return;
                  }
                  setView({
                    grant,
                    name: context.name,
                    machineId: context.machineId,
                  });
                  bridging.current = true;
                  bridgeTimer.current = setTimeout(desktopShown, 15_000);
                })
                .catch(() => {
                  if (signInContext.current !== context) return;
                  closeSignIn();
                  setError(
                    `${context.name} signed in, but its desktop did not come online. Try Connect again.`,
                  );
                });
            }}
          />
        </ApprovedBrowser>
      )}
      {error && !entryVisible && (
        <div className="error app-error" role="alert">
          <span>{error}</span>
          <button type="button" aria-label="Close" onClick={() => setError("")}>
            ×
          </button>
        </div>
      )}
      {!workspaceOpen && (
        <footer>
          <span>Beacon Remote</span>
          <nav aria-label="Footer">
            <a href="#downloads">Download</a>
            <a href="#support">Support</a>
            <a href="#security">Security</a>
            <a href="/privacy">Privacy</a>
            <a href="/terms">Terms</a>
          </nav>
        </footer>
      )}
    </main>
  );
}

watchForErrors();
watchEvents();
startApp();
createRoot(document.getElementById("root")!).render(
  <ErrorBoundary>
    {isAddPage(window.location.pathname) ? <AddDevice /> : <App />}
  </ErrorBoundary>,
);
