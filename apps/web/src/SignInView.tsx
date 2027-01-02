import { Character, toneFor } from "./Characters.js";
import { soundSupported } from "./sound-player.js";
import { TouchPointer } from "./TouchPointer.js";
import { cameraProblem, cameraSupported, openCamera } from "./camera-sender.js";
import {
  mayReadUnasked,
  readLocalClipboard,
  writeLocalClipboard,
} from "./clipboard-formats.js";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  captureFrame,
  lastFrame,
  NO_POSTER,
  rememberFrame,
} from "./last-frame.js";
import { LiveConnectionNumbers } from "./ConnectionNumbers.js";
import { whyLost } from "./trouble.js";
import { useLineTrouble } from "./useLineTrouble.js";
import { SignInConnection } from "./signin-connection.js";
import {
  browserPinStore,
  signInRefusal,
  trustChangedKey,
  type IdentityVerdict,
} from "./peer-trust.js";
import { useCoversPage } from "./covers-page.js";
import { useBackKey } from "./motion.js";
import { api, ApiError } from "./api.js";
import {
  type Machine,
  signinAuthorityState,
  type ViewerPlace,
} from "@beacon-remote/protocol";
import {
  handoffDesktop,
  cancelSignInHandoff,
  signedIn,
} from "./signin-handoff.js";
import { driveCopy } from "./google-drive.js";
import { DriveWaiting, useGoogleDrive } from "./GoogleDrive.js";
import { FileManager, useFileQueue } from "./FileManager.js";
import { filesWaiting } from "./file-queue.js";
import { droppedFiles, sendCopies } from "./file-copy.js";
import type { ViewGrant } from "./LiveView.js";
import { SessionPeople } from "./SessionPeople.js";
import {
  DownloadResume,
  FileSender,
  MAX_RECEIVE,
  transferLine,
  type Offer,
  type Transfer,
} from "./file-transfer.js";
import { attachRemoteInput } from "./remote-input.js";
import { KeyRow } from "./KeyRow.js";
import {
  BarsHandle,
  useBrief,
  usePictureZoom,
  useViewerBars,
  type ViewerState,
} from "./viewer-bars.js";
import type { TouchMode } from "./touch-input.js";
import {
  readViewPreferences,
  saveViewPreferences,
  openingDisplay,
} from "./view-preferences.js";
import {
  ClipboardClient,
  ClipboardRefused,
  MAX_WRITE_CHARS,
  type ClipboardMode,
} from "./clipboard-client.js";
import {
  permissionRequests,
  type PermissionRequestView,
} from "./permission-requests.js";
import { PrintClient, PrintRefused } from "./print-client.js";
import { useDeviceCopies } from "./device-copies.js";
import { DriveClient } from "./drive-client.js";
import type { CheckClient } from "./check-client.js";
import { CheckPanel } from "./CheckPanel.js";
import type { TerminalClient } from "./terminal-client.js";
import { canTunnel, PortTunnels, type Tunnel } from "./port-tunnels.js";
import { TunnelPanel } from "./TunnelPanel.js";
import { chooseLessData, usesLessData, watchLine } from "./less-data.js";
import { OwnNetworkNote } from "./OwnNetworkNote.js";
import { ViewerIcon } from "./viewer-icons.js";
import { wakeSignIn } from "./signin-wake.js";
import { monitorLabel, type MonitorState } from "./monitor-choice.js";
import { useDisplayWindows } from "./display-windows.js";
import { DisplayPanel, PanelTool, ViewerPanel } from "./ViewerPanels.js";
import "./signin-view.css";

// Loaded with the first terminal: most connections never open one.
const has = (what: string) =>
  typeof window.matchMedia === "function" && window.matchMedia(what).matches;
const hasTouch = has("(any-pointer: coarse)");
const hasMouse = has("(any-pointer: fine)");
const TOUCH_HINT = "beacon-remote:touch-explained-2";
const loadTerminal = () => import("./TerminalPanel.js");
const TerminalPanel = lazy(() =>
  loadTerminal().then((module) => ({ default: module.TerminalPanel })),
);
const VncPanel = lazy(() => import("./VncPanel.js"));
const RdpPanel = lazy(() => import("./RdpPanel.js"));

export function SignInView({
  machineId,
  name,
  identityKey,
  homeOnly,
  machine,
  signal,
  onClose,
  onDesktop,
  onSignedIn,
  startWith,
  goOn,
  minimized = false,
  onMinimize,
  onState,
}: {
  machineId: string;
  name: string;
  /** The key the server lists for this computer, checked against the one this browser remembers (ADR 0061). */
  identityKey: string | undefined;
  /** The computer takes connections from its own network only. */
  homeOnly?: boolean | undefined;
  /** As the list last showed it, to explain a connection that failed. */
  machine?: Machine | undefined;
  signal: AbortSignal;
  onClose: () => void;
  onDesktop: (grant: ViewGrant, transfer: () => void) => boolean;
  // Windows signed in but the sign-in service could not hand its connection over: open the desktop the ordinary
  // way (this view stays on screen with its last picture until the desktop shows).
  onSignedIn?: () => void;
  /** Open a terminal (ADR 0080) or the files (ADR 0104) instead of the picture once Windows is signed in. */
  startWith?: "terminal" | "files" | "check";
  /** ADR 0120: ends the connection another device of this person has, and opens the same tool and display. */
  goOn?: ViewerPlace;
  /** Out of sight while the person does something else; the connection goes on. */
  minimized?: boolean;
  onMinimize?: () => void;
  onState?: (state: ViewerState) => void;
}) {
  const signedInHandler = useRef(onSignedIn);
  signedInHandler.current = onSignedIn;
  const video = useRef<HTMLVideoElement>(null),
    shell = useRef<HTMLElement>(null),
    stopButton = useRef<HTMLButtonElement>(null);
  const connection = useRef<SignInConnection | null>(null);
  const desktopHandler = useRef(onDesktop);
  desktopHandler.current = onDesktop;
  // ADR 0068: with one connection the same view goes on to show the owner's desktop after signing in.
  const [showingDesktop, setShowingDesktop] = useState(false);
  const showingDesktopRef = useRef(showingDesktop);
  showingDesktopRef.current = showingDesktop;
  // When the computer itself last said it shows the desktop; the server's view lags it by a few seconds.
  const desktopSaidAt = useRef(0);
  // Why the computer said it is ending the connection, if it did.
  const endedReason = useRef<string | null>(null);
  const [removed, setRemoved] = useState(false);
  // Open on another device now: this page comes back only when the person asks.
  const goingOn = useRef(goOn !== undefined);
  const [movedAway, setMovedAway] = useState(false);
  // It ended because nothing got through, not because somebody ended it.
  const [unreached, setUnreached] = useState(false);
  /** Whether this page ever had a picture: an end before that is a failed start, not a loss. */
  const everShown = useRef(false);
  // One connection throughout (ADR 0068): no handoff to a second connection; a drop reconnects the same way.
  const oneConnection = useRef(false);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const said = (event: Event) => {
      endedReason.current = String((event as CustomEvent).detail);
    };
    element.addEventListener("beacon-ended", said);
    return () => element.removeEventListener("beacon-ended", said);
  }, []);
  // Nobody used the connection for the time the owner chose: the computer asks a minute before it ends it.
  const [idleWarning, setIdleWarning] = useState(false);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const said = (event: Event) =>
      setIdleWarning(((event as CustomEvent).detail as number) > 0);
    element.addEventListener("beacon-idle", said);
    return () => element.removeEventListener("beacon-idle", said);
  }, []);
  // Privacy mode on the owner's desktop: the computer's own monitor is blanked while you work. Windows ends it on any
  // screen change (Ctrl+Alt+Del, the lock screen), so leaving the desktop resets it here too.
  const [privacy, setPrivacy] = useState(false);
  // The owner's monitors, when the computer has more than one: which is shown, and a button to show the next.
  const [monitors, setMonitors] = useState<MonitorState>({
    count: 1,
    index: 0,
    all: false,
    canShowAll: false,
  });
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const update = (event: Event) => {
      setMonitors((event as CustomEvent).detail as MonitorState);
      // The computer sends its monitors only once it shows the owner's desktop: say so now, not at the next poll.
      desktopSaidAt.current = Date.now();
      setShowingDesktop(true);
    };
    element.addEventListener("beacon-monitors", update);
    return () => element.removeEventListener("beacon-monitors", update);
  }, []);
  useEffect(() => {
    if (!showingDesktop) setPrivacy(false);
  }, [showingDesktop]);
  // Files over the same connection (stage 2): sending, and saving what the computer offers.
  const files = useRef<FileSender | null>(null);
  const downloads = useRef(new DownloadResume());
  const [fileReady, setFileReady] = useState(false);
  const [transfer, setTransfer] = useState<Transfer | null>(null);
  const [offer, setOffer] = useState<Offer | null>(null);
  const google = useGoogleDrive();
  const [googleError, setGoogleError] = useState("");
  // The clipboard over the same connection, with the live permission the computer asks its owner for.
  const clipboard = useRef<ClipboardClient | null>(null);
  const [clipMode, setClipMode] = useState<ClipboardMode | null>(null);
  const [clipStatus, setClipStatus] = useState("");
  // What is over is said for a moment; only what still goes on ("Sending…") stays.
  useEffect(() => {
    if (!clipStatus || clipStatus.endsWith("…")) return;
    const timer = setTimeout(() => setClipStatus(""), 6_000);
    return () => clearTimeout(timer);
  }, [clipStatus]);
  const transferOver =
    transfer !== null &&
    ["done", "cancelled", "failed"].includes(transfer.status);
  useEffect(() => {
    if (!transferOver) return;
    const timer = setTimeout(() => setTransfer(null), 6_000);
    return () => clearTimeout(timer);
  }, [transferOver, transfer]);
  const [touchMode, setTouchMode] = useState<TouchMode>(
    () => readViewPreferences(machineId).touch ?? "direct",
  );
  const touchModeRef = useRef(touchMode);
  touchModeRef.current = touchMode;
  const [permissionView, setPermissionView] = useState<PermissionRequestView>({
    options: [],
    status: "",
    busy: false,
    canCancel: false,
  });
  const permissions = useRef<ReturnType<typeof permissionRequests> | null>(
    null,
  );
  permissions.current ??= permissionRequests(
    (command) => connection.current?.permission(command),
    setPermissionView,
  );
  // When each tool was last approved. Right after Allow the owner may still be choosing (a folder, a printer), and
  // the computer answers "not yet" meanwhile; asking again then would put a second prompt in front of them.
  const approvedAt = useRef(new Map<string, number>());
  const askFor = (
    scope: "clipboard" | "print" | "drive",
    waiting: string,
    unavailable: string,
  ) => {
    const approved = approvedAt.current.get(scope);
    if (approved !== undefined && Date.now() - approved < 90_000) {
      setClipStatus(waiting);
      return;
    }
    if (!permissionView.options.includes(scope)) {
      setClipStatus(unavailable);
      return;
    }
    setClipStatus("");
    permissions.current?.request(scope);
  };
  const clipboardRefused = (error: unknown) => {
    if (
      error instanceof ClipboardRefused &&
      error.reason === "needs-approval"
    ) {
      askFor(
        "clipboard",
        "Approved on the computer. Try again in a moment.",
        "Clipboard not allowed for this connection.",
      );
      return;
    }
    setClipStatus(
      error instanceof Error ? error.message : "The clipboard request failed.",
    );
  };
  // Printing over the same connection, to the printer the computer's owner chose when they allowed it.
  const printer = useRef<PrintClient | null>(null);
  const printInput = useRef<HTMLInputElement>(null);
  const [printReady, setPrintReady] = useState(false);
  const printTo = useRef("");
  const startPrint = async () => {
    const client = printer.current;
    if (!client) return;
    setClipStatus("");
    try {
      const name = (await client.printers())[0];
      if (!name) {
        setClipStatus("No printer chosen. Ask again.");
        return;
      }
      printTo.current = name;
      printInput.current?.click();
    } catch (error) {
      if (error instanceof PrintRefused && error.reason === "not-permitted") {
        askFor(
          "print",
          "Approved. They are choosing a printer.",
          "Printing not allowed for this connection.",
        );
        return;
      }
      setClipStatus(
        error instanceof Error ? error.message : "Printing failed.",
      );
    }
  };
  const printFile = async (file: File | undefined) => {
    const client = printer.current;
    const name = printTo.current;
    if (!client || !file || !name) return;
    setClipStatus(`Sending ${file.name} to ${name}…`);
    try {
      await client.printFile(
        Date.now() % 4_000_000_000,
        name,
        new Uint8Array(await file.arrayBuffer()),
      );
      setClipStatus(`Printed ${file.name} on ${name}.`);
    } catch (error) {
      setClipStatus(
        error instanceof Error ? error.message : "Printing failed.",
      );
    }
  };
  // The folder the computer's owner shared, over the same connection: browse it and download files.
  const drive = useRef<DriveClient | null>(null);
  const [driveReady, setDriveReady] = useState(false);
  // Everything copied, both ways, one file at a time. It waits while the connection is away and then carries on.
  const { queue, jobs } = useFileQueue();
  const [filesOpen, setFilesOpen] = useState(
    startWith === "files" || goOn?.tool === "picture-files",
  );
  const copies = useDeviceCopies(
    () => drive.current,
    driveReady,
    name,
    filesOpen,
  );
  // ADR 0104: only the files, and no picture until the person asks for the desktop.
  const [filesAlone, setFilesAlone] = useState(startWith === "files");
  const sendDropped = (data: DataTransfer) => {
    droppedFiles(data)
      .then((list) => queue.current?.add(sendCopies(list, () => files.current)))
      .catch((error: Error) => setClipStatus(error.message));
  };
  const sendClipboard = async () => {
    const client = clipboard.current;
    if (!client) return;
    let text: string;
    let html: string | undefined;
    let image: Blob | undefined;
    try {
      ({ text, html, image } = await readLocalClipboard());
      setClipAsks(!(await mayReadUnasked()));
    } catch {
      setClipStatus(
        "Allow clipboard access in your browser to send your clipboard.",
      );
      return;
    }
    if (!text && image) {
      if (!client.images) {
        setClipStatus(
          "This computer cannot take images yet. Update Beacon Remote on it.",
        );
        return;
      }
      try {
        await client.writeImage(image);
        setClipStatus("Sent your image to the computer.");
      } catch (error) {
        clipboardRefused(error);
      }
      return;
    }
    if (!text) {
      setClipStatus("Your clipboard has no text to send.");
      return;
    }
    if ([...text].length > MAX_WRITE_CHARS) {
      setClipStatus(new ClipboardRefused("too-long").message);
      return;
    }
    try {
      await client.write(text, html);
      setClipStatus("Sent your clipboard to the computer.");
    } catch (error) {
      clipboardRefused(error);
    }
  };
  // Automatic clipboard (the owner's own trusted computer): copy something anywhere on this device, come back to the
  // view, paste there. The computer pushes its own copies here; this sends ours whenever the page gets focus again.
  const lastPushed = useRef<string | null>(null);
  // Not allowed by the browser yet: the button stays, and pressing it is what asks.
  const [clipAsks, setClipAsks] = useState(false);
  useEffect(() => {
    if (clipMode !== "auto") return;
    const push = () => {
      const client = clipboard.current;
      if (!client || document.hidden || !navigator.clipboard?.readText) return;
      void mayReadUnasked()
        .then((may) => {
          setClipAsks(!may);
          return may ? readLocalClipboard() : null;
        })
        .then((content) => {
          if (!content) return;
          const { text, html, image } = content;
          // A copied image goes too, once (its size tells this copy from the last one).
          if (!text && image && client.images) {
            const key = `image:${image.size}`;
            if (key === lastPushed.current) return;
            lastPushed.current = key;
            return client.writeImage(image);
          }
          if (
            !text ||
            text === lastPushed.current ||
            [...text].length > MAX_WRITE_CHARS
          )
            return;
          lastPushed.current = text;
          return client.write(text, html);
        })
        .catch(() => {});
    };
    push();
    window.addEventListener("focus", push);
    return () => window.removeEventListener("focus", push);
  }, [clipMode]);
  const getClipboard = async () => {
    const client = clipboard.current;
    if (!client) return;
    try {
      const { text, truncated, html, image } = await client.read();
      await writeLocalClipboard({ text, html, image });
      if (image) {
        setClipStatus("Copied the computer's image.");
        return;
      }
      setClipStatus(
        truncated
          ? "Too long: copied only the start."
          : "Copied the computer's clipboard.",
      );
    } catch (error) {
      clipboardRefused(error);
    }
  };
  // Roadmap M2: what was sent is also on the computer's clipboard, ready to paste in Explorer (unless clipboard sharing
  // is off there). Files of a folder stay together in Downloads instead.
  const pasted = useRef(new Set<number>());
  useEffect(() => {
    const up = jobs.filter((job) => job.direction === "up");
    if (up.some((job) => job.status === "active" || job.status === "waiting"))
      return;
    const sent = up.filter(
      (job) => job.status === "done" && !pasted.current.has(job.id),
    );
    for (const job of sent) pasted.current.add(job.id);
    const client = clipboard.current;
    if (
      !sent.length ||
      sent.some((job) => job.folder.length > 0) ||
      !client?.files ||
      clipMode === "off"
    )
      return;
    void client
      .writeFiles(sent.length)
      .then(() => {
        setTransfer((now) => (now?.status === "done" ? null : now));
        setClipStatus(
          sent.length === 1
            ? `Sent ${sent[0]!.name}. You can also paste it there.`
            : `Sent ${sent.length} files. You can also paste them there.`,
        );
      })
      .catch(() => undefined);
  }, [jobs, clipMode]);
  const [status, setStatus] = useState("Connecting…"),
    [ended, setEnded] = useState(false),
    [input, setInput] = useState(false),
    [picture, setPicture] = useState(false),
    [needsPlay, setNeedsPlay] = useState(false);
  // Control is ready: typing goes to the computer at once (the password, then the desktop), no first click needed.
  useEffect(() => {
    if (input && picture && !ended)
      video.current?.focus({ preventScroll: true });
  }, [input, picture, ended]);
  const [fullscreen, setFullscreen] = useState(false);
  // The computer takes relative mouse moves, and whether the pointer is locked in the picture now.
  const [relativeMouse, setRelativeMouse] = useState(false);
  // Roadmap M7: one application window instead of the whole screen.
  const [appWindows, setAppWindows] = useState<{
    offered: boolean;
    shown: number | null;
  }>({ offered: false, shown: null });
  const [windowList, setWindowList] = useState<
    { id: number; title: string }[] | null
  >(null);
  const [panel, setPanel] = useState<
    "display" | "more" | "tunnels" | "connection" | null
  >(null);
  // Coming back from minimized starts at the picture, not at a menu left open.
  useEffect(() => {
    if (minimized) setPanel(null);
  }, [minimized]);
  // The key row takes the place of the buttons below while the on-screen keyboard is in use.
  const [keysOpen, setKeysOpen] = useState(false);
  const closePanel = () => {
    setPanel(null);
    video.current?.focus({ preventScroll: true });
  };
  // The phone's Back closes an open panel first, then minimizes.
  useBackKey(panel !== null && !minimized, closePanel);
  // Roadmap M5: the computer offers its sound, and whether it is on.
  const [soundOffered, setSoundOffered] = useState(false);
  const [soundOn, setSoundOn] = useState(false);
  const soundWanted = useRef(false);
  const soundRetries = useRef<number[]>([]);
  const startSound = useRef<() => boolean>(() => false);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) => {
      const can = (event as CustomEvent).detail === true;
      setSoundOffered(can);
      // A new connection knows nothing of the sound the last one played.
      if (can && soundWanted.current) startSound.current();
    };
    element.addEventListener("beacon-sound-offered", offered);
    return () => element.removeEventListener("beacon-sound-offered", offered);
  }, []);
  // ADR 0080: a terminal over the picture. It stays open while the picture is shown, and is asked for again on a new
  // connection.
  const [terminalOffered, setTerminalOffered] = useState(false);
  const [terminalOpen, setTerminalOpen] = useState(startWith === "terminal");
  // While it connects, so that a slow connection does not wait for one after the other.
  useEffect(() => {
    if (startWith === "terminal") void loadTerminal().catch(() => undefined);
  }, [startWith]);
  const [terminalShown, setTerminalShown] = useState(true);
  const [terminalClient, setTerminalClient] = useState<TerminalClient | null>(
    null,
  );
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) =>
      setTerminalOffered((event as CustomEvent).detail === true);
    element.addEventListener("beacon-terminal-offered", offered);
    return () =>
      element.removeEventListener("beacon-terminal-offered", offered);
  }, []);
  useEffect(() => {
    const element = video.current;
    if (!element || !terminalOffered || !terminalOpen) return;
    const active = connection.current;
    let opened: TerminalClient | null = null;
    active?.expectTerminal((client) => {
      opened = client;
      setTerminalClient(client);
    });
    element.dispatchEvent(new CustomEvent("beacon-terminal", { detail: true }));
    return () => {
      active?.expectTerminal(null);
      element.dispatchEvent(
        new CustomEvent("beacon-terminal", { detail: false }),
      );
      opened?.close();
      setTerminalClient(null);
    };
  }, [terminalOffered, terminalOpen]);
  // ADR 0118: a check for what is wrong, over the picture like the terminal.
  const [checkOffered, setCheckOffered] = useState(false);
  const [checkOpen, setCheckOpen] = useState(startWith === "check");
  const [checkClient, setCheckClient] = useState<CheckClient | null>(null);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) =>
      setCheckOffered((event as CustomEvent).detail === true);
    element.addEventListener("beacon-check-offered", offered);
    return () => element.removeEventListener("beacon-check-offered", offered);
  }, []);
  useEffect(() => {
    const element = video.current;
    if (!element || !checkOffered || !checkOpen) return;
    const active = connection.current;
    let opened: CheckClient | null = null;
    active?.expectCheck((client) => {
      opened = client;
      setCheckClient(client);
    });
    element.dispatchEvent(new CustomEvent("beacon-check", { detail: true }));
    return () => {
      active?.expectCheck(null);
      element.dispatchEvent(new CustomEvent("beacon-check", { detail: false }));
      opened?.close();
      setCheckClient(null);
    };
  }, [checkOffered, checkOpen]);
  // ADR 0082: tunnels to ports. They outlive a dropped connection: the next one is asked for the channel again.
  useEffect(() => {
    if (!input || !showingDesktop || !has("(pointer: coarse)")) return;
    try {
      if (localStorage.getItem(TOUCH_HINT)) return;
      localStorage.setItem(TOUCH_HINT, "1");
    } catch {
      return;
    }
    const hint =
      touchModeRef.current === "trackpad"
        ? "Slide to move. Tap to click. Two fingers scroll."
        : "Tap to click. Hold for right-click.";
    setClipStatus(hint);
  }, [input, showingDesktop]);
  const [portsOffered, setPortsOffered] = useState(false);
  const [portsReady, setPortsReady] = useState(false);
  const [tunnels, setTunnels] = useState<Tunnel[]>([]);
  const [ports] = useState(() => new PortTunnels());
  // ADR 0114: the screen of another device there, in this page.
  const [vncOpen, setVncOpen] = useState(false);
  // ADR 0129: another computer's desktop there, by Remote Desktop.
  const [rdpOpen, setRdpOpen] = useState(false);
  const [connectPort] = useState(
    () => (host: string, port: number, rdp?: boolean) =>
      ports.page(host, port, rdp),
  );
  const tunnelsWanted =
    vncOpen ||
    rdpOpen ||
    tunnels.some(({ state }) => state !== "ended" && state !== "closed");
  useEffect(() => {
    ports.changed = setTunnels;
    const element = video.current;
    const offered = (event: Event) =>
      setPortsOffered((event as CustomEvent).detail === true);
    element?.addEventListener("beacon-ports-offered", offered);
    return () => {
      element?.removeEventListener("beacon-ports-offered", offered);
      ports.closeAll();
    };
  }, [ports]);
  useEffect(() => {
    if (ended) ports.closeAll();
  }, [ended, ports]);
  useEffect(() => {
    const element = video.current;
    if (!element || !portsOffered || !tunnelsWanted) return;
    const active = connection.current;
    let opened: RTCDataChannel | null = null;
    active?.expectPorts((channel) => {
      opened = channel;
      ports.attach(channel);
      const ready = () => setPortsReady(channel.readyState === "open");
      channel.addEventListener("open", ready);
      channel.addEventListener("close", ready);
      ready();
    });
    element.dispatchEvent(new CustomEvent("beacon-ports", { detail: true }));
    return () => {
      active?.expectPorts(null);
      element.dispatchEvent(new CustomEvent("beacon-ports", { detail: false }));
      ports.attach(null);
      opened?.close();
      setPortsReady(false);
    };
  }, [portsOffered, tunnelsWanted, ports]);
  // At the lock and sign-in screens the picture shows, so that the person can sign in.
  const checkInFront = checkOpen && showingDesktop;
  const terminalInFront =
    terminalOpen && terminalShown && showingDesktop && !checkInFront;
  const filesInFront = filesAlone && showingDesktop;
  const vncInFront = vncOpen && showingDesktop;
  const rdpInFront = rdpOpen && showingDesktop && !vncInFront;
  const pictureBehind =
    checkInFront ||
    terminalInFront ||
    filesInFront ||
    vncInFront ||
    rdpInFront ||
    minimized;
  useEffect(() => {
    // Said either way: the connection may have begun without the picture.
    if (terminalOffered)
      video.current?.dispatchEvent(
        new CustomEvent("beacon-picture", { detail: !pictureBehind }),
      );
  }, [terminalOffered, pictureBehind]);
  // ADR 0110: less data for the picture. Decided anew when the phone moves between Wi-Fi and mobile data.
  const [lessDataOffered, setLessDataOffered] = useState(false);
  const [lessData, setLessData] = useState(usesLessData);
  useEffect(() => {
    const element = video.current;
    const offered = (event: Event) =>
      setLessDataOffered((event as CustomEvent).detail === true);
    element?.addEventListener("beacon-less-data-offered", offered);
    const stop = watchLine(() => setLessData(usesLessData()));
    return () => {
      element?.removeEventListener("beacon-less-data-offered", offered);
      stop();
    };
  }, []);
  useEffect(() => {
    if (lessDataOffered)
      video.current?.dispatchEvent(
        new CustomEvent("beacon-less-data", { detail: lessData }),
      );
  }, [lessDataOffered, lessData]);
  const beginsBehind = useRef(false);
  beginsBehind.current =
    checkOpen || (terminalOpen && terminalShown) || filesAlone || minimized;
  // Roadmap M6: this device's camera as a camera on the computer. Off on every new connection.
  const [cameraOffered, setCameraOffered] = useState(false);
  const [cameraOn, setCameraOn] = useState(false);
  const cameraAsking = useRef(false);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) =>
      setCameraOffered((event as CustomEvent).detail === true);
    element.addEventListener("beacon-camera-offered", offered);
    return () => element.removeEventListener("beacon-camera-offered", offered);
  }, []);
  const toggleCamera = async () => {
    const tell = (on: boolean) =>
      video.current?.dispatchEvent(
        new CustomEvent("beacon-camera", { detail: on }),
      );
    if (cameraOn) {
      connection.current?.expectCamera(null);
      tell(false);
      setCameraOn(false);
      return;
    }
    if (!cameraSupported()) {
      setStatus("Using your camera needs Chrome or Edge.");
      return;
    }
    const active = connection.current;
    if (!active || cameraAsking.current) return;
    cameraAsking.current = true;
    let stream: MediaStream;
    try {
      stream = await openCamera();
    } catch (error) {
      setStatus(cameraProblem(error));
      return;
    } finally {
      cameraAsking.current = false;
    }
    // The browser's question can take a while: the connection may have changed meanwhile.
    if (connection.current !== active) {
      for (const track of stream.getTracks()) track.stop();
      return;
    }
    active.expectCamera(stream, () => {
      tell(false);
      setCameraOn(false);
      setStatus("Your camera is off.");
    });
    tell(true);
    setCameraOn(true);
  };
  // Roadmap M4: a folder of this device shared as a drive on the computer.
  const [folderOffered, setFolderOffered] = useState(false);
  const [sharedFolder, setSharedFolder] = useState<string | null>(null);
  // Read-write only when the computer offers it and the person ticks the box before picking (ADR 0072).
  const [folderWriteOffered, setFolderWriteOffered] = useState(false);
  const [allowFolderChanges, setAllowFolderChanges] = useState(false);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) =>
      setFolderOffered((event as CustomEvent).detail === true);
    const writeOffered = (event: Event) =>
      setFolderWriteOffered((event as CustomEvent).detail === true);
    element.addEventListener("beacon-folder-offered", offered);
    element.addEventListener("beacon-folder-write-offered", writeOffered);
    return () => {
      element.removeEventListener("beacon-folder-offered", offered);
      element.removeEventListener("beacon-folder-write-offered", writeOffered);
    };
  }, []);
  const toggleFolder = async () => {
    if (sharedFolder !== null) {
      connection.current?.expectFolder(null, null);
      video.current?.dispatchEvent(
        new CustomEvent("beacon-share-folder", { detail: false }),
      );
      setSharedFolder(null);
      setStatus("Your folder is no longer shared.");
      return;
    }
    const picker = (
      window as Window & {
        showDirectoryPicker?: (options?: {
          mode?: "read" | "readwrite";
        }) => Promise<FileSystemDirectoryHandle>;
      }
    ).showDirectoryPicker;
    if (!picker) {
      setStatus("Sharing a folder needs Chrome or Edge.");
      return;
    }
    // Asking for read-write makes the browser confirm it with its own prompt: a second consent the computer
    // cannot get around.
    const write = folderWriteOffered && allowFolderChanges;
    let root: FileSystemDirectoryHandle;
    try {
      root = await picker({ mode: write ? "readwrite" : "read" });
    } catch {
      return; // The person closed the picker or refused changes.
    }
    const kind = write ? "the computer can change files in it" : "read-only";
    connection.current?.expectFolder(
      root,
      (status) => {
        if (status === "unavailable") {
          setSharedFolder(null);
          setStatus("The computer could not show your folder as a drive.");
        } else if (status === "ended") {
          setSharedFolder(null);
          setStatus("Your folder is no longer on the computer.");
        } else if (status === "paused")
          setStatus(`Your folder "${root.name}" comes back after signing in.`);
        else
          setStatus(
            `Your folder "${root.name}" is on the computer as ${status.letter ?? "a drive"} (${kind}).`,
          );
      },
      write,
    );
    video.current?.dispatchEvent(
      new CustomEvent("beacon-share-folder", { detail: true }),
    );
    setSharedFolder(root.name);
  };
  // Browsers let a page start sound only after a click; the first one is on the button, and it counts from then on.
  startSound.current = () => {
    if (!soundSupported()) return false;
    connection.current?.expectSound(new AudioContext());
    video.current?.dispatchEvent(
      new CustomEvent("beacon-sound", { detail: true }),
    );
    return true;
  };
  const toggleSound = () => {
    const on = !soundOn;
    if (on && !startSound.current()) {
      setClipStatus("This browser cannot play the computer's sound.");
      return;
    }
    if (!on) {
      connection.current?.expectSound(null);
      video.current?.dispatchEvent(
        new CustomEvent("beacon-sound", { detail: false }),
      );
    }
    soundWanted.current = on;
    setSoundOn(on);
  };
  // The player gave up: start over, but not for ever. Then the button says off, which is the truth.
  const soundEnded = () => {
    const now = performance.now();
    soundRetries.current = soundRetries.current.filter((at) => now - at < 6e4);
    video.current?.dispatchEvent(
      new CustomEvent("beacon-sound", { detail: false }),
    );
    if (soundRetries.current.length >= 3) {
      soundWanted.current = false;
      setSoundOn(false);
      setClipStatus("The sound stopped. Press Sound to start it again.");
      return;
    }
    soundRetries.current.push(now);
    setTimeout(() => {
      if (soundWanted.current) startSound.current();
    }, 1_000);
  };
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) =>
      setAppWindows(
        (event as CustomEvent).detail as {
          offered: boolean;
          shown: number | null;
        },
      );
    const listed = (event: Event) =>
      setWindowList(
        (event as CustomEvent).detail as { id: number; title: string }[],
      );
    element.addEventListener("beacon-app-windows", offered);
    element.addEventListener("beacon-window-list", listed);
    return () => {
      element.removeEventListener("beacon-app-windows", offered);
      element.removeEventListener("beacon-window-list", listed);
    };
  }, []);
  // The windows open on the computer, kept current while they are offered to choose from.
  useEffect(() => {
    if (panel !== "display" || !appWindows.offered) return;
    const ask = () =>
      video.current?.dispatchEvent(
        new CustomEvent("beacon-window", { detail: "list" }),
      );
    setWindowList(null);
    ask();
    const timer = setInterval(ask, 3000);
    return () => clearInterval(timer);
  }, [panel, appWindows.offered]);
  const chooseWindow = (detail: number | "screen") => {
    video.current?.dispatchEvent(new CustomEvent("beacon-window", { detail }));
  };
  const [pointerLocked, setPointerLocked] = useState(false);
  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const offered = (event: Event) =>
      setRelativeMouse((event as CustomEvent).detail === true);
    const changed = () =>
      setPointerLocked(document.pointerLockElement === element);
    element.addEventListener("beacon-relative-mouse", offered);
    document.addEventListener("pointerlockchange", changed);
    return () => {
      element.removeEventListener("beacon-relative-mouse", offered);
      document.removeEventListener("pointerlockchange", changed);
    };
  }, []);
  const [attentionPending, setAttentionPending] = useState(false);
  // Windows puts an idle password prompt away after a short while; the view raises it again and reconnects, as a
  // person at the keyboard would by pressing a key, a few times per opening.
  const [attempt, setAttempt] = useState(0);
  // The displays as this computer was last viewed. Asked once per connection, after its first picture; the button
  // changes it afterwards.
  const askedForDisplay = useRef(-1);
  useEffect(() => {
    if (!picture || monitors.count < 2) return;
    if (askedForDisplay.current === attempt) return;
    askedForDisplay.current = attempt;
    const detail = openingDisplay(machineId, monitors);
    if (detail !== null)
      video.current?.dispatchEvent(
        new CustomEvent("beacon-monitor", { detail }),
      );
  }, [picture, monitors, attempt, machineId]);
  // Displays in windows of their own (ADR 0122). What was shown before them comes back after the last one.
  const beforeWindows = useRef<number | "all" | null>(null);
  const showMonitor = useCallback(
    (next: number | "all") => {
      saveViewPreferences(machineId, {
        displays: next === "all" ? "all" : "one",
        ...(next === "all" ? {} : { display: next }),
      });
      video.current?.dispatchEvent(
        new CustomEvent("beacon-monitor", { detail: next }),
      );
    },
    [machineId],
  );
  const windows = useDisplayWindows(video, name, monitors, ended);
  const apartNow = windows.apart.length;
  useEffect(() => {
    if (apartNow || beforeWindows.current === null) return;
    const before = beforeWindows.current;
    beforeWindows.current = null;
    if (before !== "all") showMonitor(before);
  }, [apartNow, showMonitor]);
  // The last picture of this computer, shown while a stream is being replaced instead of a black screen.
  // Whether the computer's screen is on this page now, with or without control yet.
  const [shown, setShown] = useState(false);
  const [still, setStill] = useState<string | undefined>(() =>
    lastFrame(machineId),
  );
  const latest = useRef<string | undefined>(lastFrame(machineId));
  // While the picture is live, keep a recent still of it for the moments between streams.
  useEffect(() => {
    if (!picture) return;
    const keep = () => {
      const frame = captureFrame(video.current);
      if (!frame) return;
      latest.current = frame;
      rememberFrame(machineId, frame);
    };
    keep();
    const timer = setInterval(keep, 1500);
    return () => clearInterval(timer);
  }, [picture, machineId]);
  // While the picture is live, ask now and then whether Windows is signed in, so the title says what is shown.
  useEffect(() => {
    if (!picture) return;
    let current = true;
    const look = () =>
      void signedIn(machineId).then((value) => {
        // A "not signed in" that may predate the computer's own word is ignored for a short while.
        if (current && (value || Date.now() - desktopSaidAt.current > 12_000))
          setShowingDesktop(value);
      });
    look();
    const timer = setInterval(look, 3000);
    return () => {
      current = false;
      clearInterval(timer);
    };
  }, [picture, machineId]);
  // Someone other than the owner signed in at the computer (its own report): stop here and say so, whatever the
  // connection was doing (handing over, reconnecting, opening the desktop).
  useEffect(() => {
    if (ended) return;
    let current = true;
    const look = async () => {
      const state = await api<unknown>(
        `machines/${machineId}/signin-authority`,
        undefined,
        AbortSignal.timeout(3000),
      )
        .then((raw) => signinAuthorityState.safeParse(raw))
        .catch(() => null);
      if (!current || !state?.success) return;
      oneConnection.current = state.data.continuity === true;
      if (state.data.elsewhere && !goingOn.current) {
        connection.current?.stop();
        setInput(false);
        setPicture(false);
        setEnded(true);
        setMovedAway(true);
        setStatus("Open on another device now.");
        return;
      }
      if (state.data.state !== "other-user") return;
      endedReason.current = "another-user";
      connection.current?.stop();
      setInput(false);
      setPicture(false);
      setEnded(true);
      setStatus("Someone else signed in on this computer.");
    };
    void look();
    const timer = setInterval(() => void look(), 2000);
    return () => {
      current = false;
      clearInterval(timer);
    };
  }, [ended, machineId]);
  useCoversPage(shell, !minimized, stopButton);
  const reconnects = useRef(0);
  /** When this connection's picture came, 0 before that. */
  const held = useRef(0);
  /** For the connection's details: how long the first picture took, and how often it came back since. */
  const came = useRef({
    asked: performance.now(),
    first: null as number | null,
    again: 0,
    at: null as number | null,
  });
  const listedKey = useRef(identityKey);
  listedKey.current = identityKey;
  const identityVerdict = useRef<IdentityVerdict | null>(null);
  // Who the computer proved to be: a first key (to compare) or a changed one (to accept) stays on screen.
  const [identity, setIdentity] = useState<IdentityVerdict | null>(null);
  useEffect(() => {
    const abort = new AbortController();
    let disposed = false;
    let handingOff = false;
    // The computer's one place was taken at the last try.
    let taken = false;
    const clear = () => {
      const element = video.current;
      if (element) {
        element.pause();
        element.srcObject = null;
      }
    };
    const play = () => {
      void video.current
        ?.play()
        .then(() => {
          if (!disposed) setNeedsPlay(false);
        })
        .catch((error: unknown) => {
          // Only when the browser wants a tap first; a picture that was replaced while it started is not that.
          if (
            !disposed &&
            error instanceof Error &&
            error.name === "NotAllowedError"
          )
            setNeedsPlay(true);
        });
    };
    const endForGood = () => {
      setEnded(true);
      setUnreached(everShown.current || !taken);
      setStatus(
        everShown.current
          ? "Connection lost."
          : taken
            ? "Someone else is connected."
            : "Could not reach the computer.",
      );
    };
    // A phone that was put away stops this page altogether. Wait for the person to look again before connecting.
    const whenSeen = (then: () => void) => {
      if (!document.hidden) {
        then();
        return;
      }
      document.addEventListener(
        "visibilitychange",
        () => {
          if (!disposed) then();
        },
        { once: true, signal: abort.signal },
      );
    };
    const rewake = () => {
      if (
        disposed ||
        endedReason.current === "another-user" ||
        endedReason.current === "stopped" ||
        endedReason.current === "idle"
      )
        return;
      // Five attempts in a row, or three when it never showed a picture. A connection that held its picture for a while
      // starts the count again.
      if (held.current && performance.now() - held.current > 10_000)
        reconnects.current = 0;
      held.current = 0;
      if (reconnects.current >= (everShown.current ? 5 : 3)) {
        if (document.hidden)
          whenSeen(() => {
            reconnects.current = 0;
            rewake();
          });
        else endForGood();
        return;
      }
      reconnects.current += 1;
      setEnded(false);
      setStatus(everShown.current ? "Reconnecting…" : "Still trying…");
      // A computer that lost its network looks for a while like one that has nothing to connect to. With one connection
      // throughout there is no other way in to turn to, so keep trying until it is back; End stops it.
      const patience: [number, number] = oneConnection.current
        ? [120_000, 120_000]
        : [20_000, 8000];
      // The screen this connection showed went away (locked, Switch user, signed out): follow to the sign-in screen
      // that replaces it, allowing a few seconds for the computer's report to catch up.
      void wakeSignIn(
        machineId,
        AbortSignal.any([signal, abort.signal]),
        ...patience,
      ).then(async (ready) => {
        if (disposed) return;
        if (ready) {
          setAttempt((value) => value + 1);
          return;
        }
        let gone = false;
        const now = await api<unknown>(
          `machines/${machineId}/signin-authority`,
          undefined,
          AbortSignal.timeout(3000),
        )
          .then((raw) => signinAuthorityState.safeParse(raw))
          .catch((error: unknown) => {
            gone = error instanceof ApiError && error.status === 404;
            return null;
          });
        if (disposed) return;
        if (gone) {
          setEnded(true);
          setRemoved(true);
          setStatus("Access to this computer was removed.");
          return;
        }
        if (now?.success && now.data.elsewhere) {
          setEnded(true);
          setMovedAway(true);
          setStatus("Open on another device now.");
          return;
        }
        if (now?.success && now.data.ownerFirst) {
          setEnded(true);
          setStatus("The owner connected.");
          return;
        }
        if (now?.success && now.data.state === "other-user") {
          endedReason.current = "another-user";
          setEnded(true);
          setStatus("Someone else signed in on this computer.");
          return;
        }
        endForGood();
      });
    };
    void SignInConnection.start(
      machineId,
      {
        makeRoom: async () => {
          if (!goingOn.current) return;
          await api(`machines/${machineId}/signin-go-on`, {}, abort.signal);
          const either = AbortSignal.any([signal, abort.signal]);
          if (!(await wakeSignIn(machineId, either, 25_000, 25_000)))
            throw new Error("The computer did not answer");
          goingOn.current = false;
        },
        identityKey: listedKey.current,
        pictureBehind: () => beginsBehind.current,
        identity: (verdict) => {
          identityVerdict.current = verdict;
          if (disposed) return;
          // A reconnection says nothing new about a key that was just shown.
          if (verdict.state !== "verified" || verdict.firstUse)
            setIdentity(verdict);
        },
        status: (message) => {
          if (disposed) return;
          const again =
            message === "Connecting…" &&
            reconnects.current > 0 &&
            !everShown.current;
          setStatus(again ? "Still trying…" : message);
        },
        stream: (stream) => {
          const element = video.current;
          if (!element) return;
          if (!stream) {
            // Keep the last picture on screen (as the video's poster) while the next stream starts. The track is
            // already stopped here, so it is the still taken while the picture was live.
            if (latest.current && !disposed) setStill(latest.current);
            clear();
            if (!disposed) {
              setShown(false);
              setPicture(false);
              setInput(false);
            }
            return;
          }
          element.srcObject = stream;
          play();
        },
        // ADR 0068 stage 2: the console connection carries the feature channels once on the owner's desktop.
        permission: (message) => {
          if (disposed) return;
          const result = permissions.current?.receive(message);
          if (result?.outcome === "approved")
            approvedAt.current.set(result.scope, Date.now());
        },
        soundEnded,
        feature: (channel) => {
          if (channel.label === "beacon-drive-v1" && !drive.current) {
            const client = new DriveClient({
              get open() {
                return channel.readyState === "open";
              },
              send: (text) => channel.send(text),
            });
            drive.current = client;
            channel.onmessage = (message) =>
              client.receive(String(message.data));
            channel.onopen = () => {
              if (disposed) return;
              setDriveReady(true);
              queue.current?.resume();
            };
            channel.onclose = () => {
              client.close();
              if (drive.current === client) drive.current = null;
              if (!disposed) {
                setDriveReady(false);
              }
            };
            if (channel.readyState === "open") setDriveReady(true);
            return;
          }
          if (channel.label === "beacon-print-v1" && !printer.current) {
            const client = new PrintClient({
              get open() {
                return channel.readyState === "open";
              },
              send: (text) => channel.send(text),
            });
            printer.current = client;
            channel.onmessage = (message) =>
              client.receive(String(message.data));
            channel.onopen = () => {
              if (!disposed) setPrintReady(true);
            };
            channel.onclose = () => {
              client.close();
              if (printer.current === client) printer.current = null;
              if (!disposed) setPrintReady(false);
            };
            if (channel.readyState === "open") setPrintReady(true);
            return;
          }
          if (channel.label === "beacon-clipboard-v1" && !clipboard.current) {
            const client = new ClipboardClient(
              {
                get open() {
                  return channel.readyState === "open";
                },
                send: (text) => channel.send(text),
              },
              {
                mode: (mode) => {
                  if (!disposed) setClipMode(mode);
                },
                // Automatic copies need the page focused; a failed copy is simply skipped.
                // Images the computer copied (Automatic): remembered like text, so they are not sent straight back.
                pushedImage: (png) => {
                  lastPushed.current = `image:${png.size}`;
                  if (navigator.clipboard)
                    void writeLocalClipboard({
                      text: "",
                      image: png,
                    }).catch(() => {});
                },
                pushed: (text, _truncated, html) => {
                  // Remember it, so coming back to the page does not send the same text straight back.
                  lastPushed.current = text;
                  if (navigator.clipboard)
                    void writeLocalClipboard({ text, html }).catch(() => {});
                },
              },
            );
            clipboard.current = client;
            channel.onmessage = (message) =>
              client.receive(String(message.data));
            channel.onopen = () => client.hello();
            channel.onclose = () => {
              client.close();
              if (clipboard.current === client) clipboard.current = null;
              if (!disposed) setClipMode(null);
            };
            if (channel.readyState === "open") client.hello();
            return;
          }
          if (channel.label === "beacon-files-v1" && !files.current) {
            const sender = new FileSender(
              channel,
              (value) => {
                if (!disposed) setTransfer(value);
              },
              (ready) => {
                if (disposed) return;
                setFileReady(ready);
                if (ready) queue.current?.resume();
              },
              (value) => {
                if (!disposed) setOffer(value);
              },
              { downloads: downloads.current },
            );
            files.current = sender;
            // The app there was closed and opened again: its next channel takes this one's place.
            channel.addEventListener("close", () => {
              if (files.current === sender) files.current = null;
            });
          }
        },
        input: (channel, scope) => {
          const element = video.current;
          if (!element) throw new Error();
          return attachRemoteInput(
            channel,
            scope.leaseId,
            element,
            (ready) => {
              if (!disposed) setInput(ready);
            },
            (cause) => connection.current?.fail(cause),
            () => touchModeRef.current,
            (message) => {
              if (!disposed) setStatus(message);
            },
            () => {},
            {
              ...scope,
              // Windows' lock screen ignores a tap by touch (it wants a swipe), but opens for a click.
              fingersAsTouch: () => showingDesktopRef.current,
              attentionState: (pending) => {
                if (!disposed) setAttentionPending(pending);
              },
            },
          );
        },
        ended: (reason) => {
          if (!disposed) {
            setInput(false);
            setPicture(false);
            setIdleWarning(false);
            // Ended for lack of use: connecting again by itself would undo it.
            if (endedReason.current === "idle") {
              connection.current?.stop();
              setEnded(true);
              setStatus("Disconnected because nobody used this connection.");
              return;
            }
            // Somebody at the computer pressed Stop: coming back by itself would undo that.
            if (endedReason.current === "stopped") {
              connection.current?.stop();
              setEnded(true);
              setStatus("Stopped at the computer.");
              return;
            }
            // The computer said another account signed in: nothing to hand over to, so say so and stop here.
            if (endedReason.current === "another-user") {
              connection.current?.stop();
              setEnded(true);
              setStatus("Someone else signed in on this computer.");
              return;
            }
            // Not proven to be the computer that was chosen: nothing was answered, and it does not try again itself.
            if (reason === "identity") {
              setEnded(true);
              setStatus(
                identityVerdict.current
                  ? signInRefusal(identityVerdict.current)
                  : "The connection ended.",
              );
              return;
            }
            const active = connection.current,
              context = active?.handoffContext();
            if (
              reason === "unavailable" &&
              !oneConnection.current &&
              active &&
              context &&
              !handingOff &&
              !signal.aborted &&
              !abort.signal.aborted
            ) {
              handingOff = true;
              setEnded(false);
              void handoffDesktop(
                machineId,
                context,
                AbortSignal.any([signal, abort.signal]),
                (message) => {
                  if (!disposed) setStatus(message);
                },
              )
                .then((grant) => {
                  if (
                    disposed ||
                    signal.aborted ||
                    abort.signal.aborted ||
                    !desktopHandler.current(grant, () => active.transfer())
                  )
                    void cancelSignInHandoff(context.leaseId, grant.id);
                })
                .catch(async () => {
                  if (disposed) return;
                  active.stop();
                  // Signed in, but no handover: continue to the desktop the ordinary way, never a dead end.
                  if (
                    signedInHandler.current &&
                    !signal.aborted &&
                    !abort.signal.aborted &&
                    (await signedIn(machineId))
                  ) {
                    if (disposed || signal.aborted || abort.signal.aborted)
                      return;
                    setStatus("Signed in. Opening your desktop…");
                    signedInHandler.current();
                    return;
                  }
                  // No desktop to hand over to: the prompt went back to the lock-screen picture.
                  if (!disposed) rewake();
                });
              return;
            }
            active?.stop();
            if (reason === "unavailable") {
              rewake();
              return;
            }
            // The page stood still longer than its permission lasts. Connecting again asks for a new one.
            if (reason === "expired" && oneConnection.current) {
              setEnded(false);
              setStatus("Reconnecting…");
              whenSeen(rewake);
              return;
            }
            setEnded(true);
            setStatus(
              reason === "expired"
                ? "Sign-in access expired."
                : reason === "stopped"
                  ? "Control stopped."
                  : "The connection ended.",
            );
          }
        },
      },
      AbortSignal.any([signal, abort.signal]),
    )
      .then((active) => {
        if (disposed) {
          active.stop();
          return;
        }
        connection.current = active;
      })
      .catch((error: unknown) => {
        // Coming back after a drop, one refused attempt is not the end: the old connection may still be closing. Nor when
        // the place is taken: a person's connection ends for the owner, whose next try gets it (ADR 0097).
        taken = error instanceof ApiError && error.status === 409;
        if (!disposed && (taken || reconnects.current > 0)) rewake();
        else if (!disposed) {
          setEnded(true);
          setStatus("Windows sign-in is unavailable. Try again.");
        }
      });
    const pagehide = () => abort.abort();
    const fullscreenChange = () => {
      const active = document.fullscreenElement === shell.current;
      setFullscreen(active);
      if (!active)
        (
          navigator as Navigator & { keyboard?: { unlock?: () => void } }
        ).keyboard?.unlock?.();
    };
    document.addEventListener("fullscreenchange", fullscreenChange);
    const firstFrame = setTimeout(() => {
      if ((video.current?.readyState ?? 0) < 2) {
        if (connection.current) connection.current.fail("no-picture");
        else abort.abort();
      }
      // Longer than a connection may take (CONNECT_MS): a slow phone also needs time to show the first picture.
    }, 35_000);
    window.addEventListener("pagehide", pagehide);
    return () => {
      disposed = true;
      clearTimeout(firstFrame);
      abort.abort();
      connection.current?.stop();
      connection.current = null;
      // The next attempt's connection brings its own tool channels.
      files.current = null;
      clipboard.current?.close();
      clipboard.current = null;
      printer.current?.close();
      printer.current = null;
      setPrintReady(false);
      drive.current?.close();
      drive.current = null;
      setDriveReady(false);
      permissions.current?.reset();
      approvedAt.current.clear();
      setFileReady(false);
      setClipMode(null);
      clear();
      window.removeEventListener("pagehide", pagehide);
      document.removeEventListener("fullscreenchange", fullscreenChange);
    };
  }, [machineId, signal, attempt]);
  const close = () => {
    connection.current?.stop();
    onClose();
  };
  const again = () => {
    endedReason.current = null;
    reconnects.current = 0;
    setEnded(false);
    setUnreached(false);
    setStatus("Connecting…");
    if (movedAway) {
      setMovedAway(false);
      goingOn.current = true;
      setAttempt((value) => value + 1);
      return;
    }
    // The computer lets go of a connection that ended: get it ready first, as the first Connect does.
    void wakeSignIn(machineId, signal, 25_000, 8000).then((ready) => {
      if (signal.aborted) return;
      if (ready) {
        setAttempt((value) => value + 1);
        return;
      }
      setEnded(true);
      setUnreached(true);
      setStatus("The computer did not answer. Try again in a moment.");
    });
  };
  // ADR 0120: the names of the open tool and display, for this person's other devices.
  const tool = checkInFront
    ? "check"
    : terminalInFront
      ? "terminal"
      : filesInFront
        ? "files"
        : filesOpen
          ? "picture-files"
          : "picture";
  const display = monitors.all ? "all" : monitors.index;
  useEffect(() => {
    const lease = connection.current?.leaseId;
    if (!shown || ended || !lease) return;
    const timer = setTimeout(() => {
      void api(`signin/leases/${lease}/place`, { tool, display }).catch(
        () => {},
      );
    }, 500);
    return () => clearTimeout(timer);
  }, [shown, ended, attempt, tool, display]);
  const said = useBrief(status, shown);
  // What is wrong with the line, looked at all along; said once for each trouble, and kept under Details.
  const lessDataFix = lessDataOffered && !lessData;
  const trouble = useLineTrouble(
    () => connection.current?.measured() ?? null,
    came,
    picture && !ended && !minimized,
  );
  const toldTrouble = useRef(new Set<string>());
  useEffect(() => {
    if (!trouble || toldTrouble.current.has(trouble.kind)) return;
    toldTrouble.current.add(trouble.kind);
    setStatus(trouble.text);
  }, [trouble]);
  const reason =
    ended && unreached
      ? whyLost(machine, navigator.onLine, everShown.current)
      : "";
  const stage = useRef<HTMLDivElement>(null);
  const zoom = usePictureZoom(stage, video);
  const bars = useViewerBars(
    picture,
    ended ||
      idleWarning ||
      filesOpen ||
      checkInFront ||
      terminalInFront ||
      panel === "tunnels" ||
      panel === "connection" ||
      Boolean(offer) ||
      permissionView.canCancel,
  );
  const state = ended ? "ended" : shown ? "viewing" : "connecting";
  const tellState = useRef(onState);
  tellState.current = onState;
  useEffect(() => tellState.current?.(state), [state]);
  return (
    <section
      ref={shell}
      className={`live-view signin-view${input && picture ? " is-controlling" : ""}${bars.phone ? " phone" : ""}${(checkInFront || terminalInFront || vncInFront) && !ended ? " terminal-front" : ""}${filesInFront && !ended ? " files-front" : ""}${minimized ? " minimized" : ""}${keysOpen ? " keys-open" : ""}`}
      data-bars={bars.away ? "away" : "shown"}
      data-state={state}
      aria-hidden={minimized}
      role="dialog"
      aria-modal="true"
      aria-label={`${name} ${showingDesktop ? "desktop" : "Windows sign-in"}`}
      onKeyDownCapture={(event) => {
        // Shift+Escape gives the keyboard back to this computer, as everywhere else; it never ends the session. On the
        // picture the input handler lets go of held keys itself. In the terminal or a panel, which keep Escape and Tab,
        // the keyboard moves to the toolbar.
        if (
          event.key === "Escape" &&
          event.shiftKey &&
          event.target !== video.current
        ) {
          event.preventDefault();
          event.stopPropagation();
          shell.current
            ?.querySelector<HTMLElement>(".viewer-toolbar button")
            ?.focus();
        }
      }}
      onKeyDown={(event) => {
        // Escape closes what lies over the picture. Only an ended session closes with it: a live one ends with End.
        if (event.key === "Escape") {
          event.preventDefault();
          if (panel) closePanel();
          else if (ended) close();
          return;
        }
        if (event.key !== "Tab") return;
        const controls = Array.from(
          shell.current?.querySelectorAll<HTMLElement>(
            'button:not([disabled]),video[tabindex="0"]',
          ) ?? [],
        ).filter((element) => element.getClientRects().length > 0);
        const first = controls[0],
          last = controls.at(-1);
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault();
          last?.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first?.focus();
        }
      }}
    >
      <header className="viewer-toolbar">
        {onMinimize && !ended && (
          <button
            type="button"
            className="viewer-back"
            title="Back to Beacon. The session stays connected."
            aria-label="Minimize"
            onClick={onMinimize}
          >
            <ViewerIcon name="back" />
            <span>Minimize</span>
          </button>
        )}
        <div className="viewer-identity">
          <Character
            className="viewer-avatar"
            tone={toneFor(machineId)}
            mood={ended ? "asleep" : shown ? "awake" : "wave"}
          />
          <div className="viewer-identity-text">
            <strong>{name}</strong>
            <span>
              {!shown
                ? "Windows"
                : showingDesktop
                  ? "Desktop"
                  : "Windows sign-in"}
            </span>
          </div>
        </div>
        <div className="viewer-spacer" />
        {!ended && picture && <SessionPeople machineId={machineId} own />}
        <button className="viewer-stop" ref={stopButton} onClick={close}>
          {ended ? (
            "Close"
          ) : (
            <>
              <span className="stop-long">End session</span>
              <span className="stop-short">End</span>
            </>
          )}
        </button>
      </header>
      {/* The viewer layout has one notice row; every notice stacks inside it. */}
      <div className="signin-notices">
        <p className="viewer-status" role="status" hidden={ended || !said}>
          {said}
        </p>
        {identity?.state === "changed" && ended && (
          <p className="viewer-status">
            <button
              type="button"
              className="viewer-identity-trust"
              onClick={() => {
                trustChangedKey(browserPinStore(), machineId, identity);
                setIdentity(null);
                again();
              }}
            >
              Trust the new key and connect
            </button>
          </p>
        )}
        {idleWarning && !ended && (
          <p className="viewer-status" role="alert">
            Still there? This connection ends in a minute because nobody has
            used it.{" "}
            <button
              type="button"
              onClick={() =>
                video.current?.dispatchEvent(new Event("beacon-still-here"))
              }
            >
              Stay connected
            </button>
          </p>
        )}
        {transfer && (
          <p className="viewer-status" role="status">
            {transferLine(transfer, jobs)}
          </p>
        )}
        {(clipStatus || permissionView.status) && (
          <p className="viewer-status" role="status">
            {/* A request in progress speaks first; after it, the latest clipboard result. */}
            {permissionView.busy
              ? permissionView.status
              : clipStatus || permissionView.status}{" "}
            {permissionView.canCancel && (
              <button
                type="button"
                className="secondary"
                onClick={() => permissions.current?.cancel()}
              >
                Cancel
              </button>
            )}
          </p>
        )}
        {offer && (
          <p className="viewer-status" role="status">
            The computer is offering {offer.name}.{" "}
            <button type="button" onClick={() => files.current?.accept(offer)}>
              Save
            </button>{" "}
            {google.available && offer.size <= MAX_RECEIVE && (
              <button
                type="button"
                className="secondary"
                disabled={google.connecting}
                onClick={() => {
                  setGoogleError("");
                  google.ready().then(
                    () =>
                      files.current?.accept(offer, (file, name) => {
                        queue.current?.add([driveCopy(file, name)]);
                        setFilesOpen(true);
                      }),
                    (failure: Error) => {
                      if (failure.name !== "AbortError")
                        setGoogleError(failure.message);
                    },
                  );
                }}
              >
                Save to Google Drive
              </button>
            )}{" "}
            <button
              type="button"
              className="secondary"
              onClick={() => files.current?.decline(offer)}
            >
              Decline
            </button>
          </p>
        )}
        {offer && googleError && (
          <p className="viewer-status" role="alert">
            {googleError}
          </p>
        )}
        {google.connecting && !filesOpen && (
          <div className="viewer-status">
            <DriveWaiting drive={google} message />
          </div>
        )}
      </div>
      {bars.phone && !ended && picture && (
        <BarsHandle away={bars.away} onToggle={bars.toggle} />
      )}
      {!ended && <KeyRow video={video} onOpen={setKeysOpen} />}
      <div className="v-body">
        {!ended && (
          <div
            className="viewer-rail"
            // The keyboard stays with the computer after a press here.
            onMouseDown={(event) => event.preventDefault()}
            role="toolbar"
            aria-label="Sign-in controls"
          >
            {input && picture && (
              <>
                <button
                  type="button"
                  className="rail-button"
                  data-rail="secure"
                  disabled={attentionPending}
                  onClick={() =>
                    video.current?.dispatchEvent(
                      new Event("beacon-secure-attention"),
                    )
                  }
                >
                  <ViewerIcon name="lock" />
                  <span>
                    Ctrl+
                    <wbr />
                    Alt+
                    <wbr />
                    Delete
                  </span>
                </button>
                {hasTouch && (
                  <button
                    type="button"
                    className="rail-button"
                    onClick={() =>
                      video.current?.dispatchEvent(new Event("beacon-keyboard"))
                    }
                  >
                    <ViewerIcon name="keyboard" />
                    <span>Keyboard</span>
                  </button>
                )}
                {showingDesktop &&
                  (monitors.count > 1 || appWindows.offered) && (
                    <button
                      type="button"
                      className="rail-button"
                      aria-expanded={panel === "display"}
                      onClick={() =>
                        setPanel(panel === "display" ? null : "display")
                      }
                    >
                      <ViewerIcon name="display" />
                      <span>
                        {appWindows.shown !== null
                          ? "One window"
                          : monitorLabel(monitors)}
                      </span>
                    </button>
                  )}
                {showingDesktop && (fileReady || driveReady) && (
                  <button
                    type="button"
                    className="rail-button"
                    aria-pressed={filesOpen}
                    title="Files and folders"
                    onClick={() => setFilesOpen((open) => !open)}
                  >
                    <ViewerIcon name="file" />
                    <span>Files</span>
                  </button>
                )}
                {bars.phone && zoom.canZoom && (
                  <button
                    type="button"
                    className="rail-button"
                    aria-label={zoom.zoomed ? "Whole screen" : "Zoom in"}
                    aria-pressed={zoom.zoomed}
                    onClick={zoom.toggle}
                  >
                    <ViewerIcon name="zoom" />
                    <span>Zoom</span>
                  </button>
                )}
              </>
            )}
            {terminalOffered && input && showingDesktop && (
              <button
                type="button"
                className="rail-button"
                data-rail="late"
                aria-pressed={terminalInFront}
                title="PowerShell on this computer"
                onClick={() => {
                  setPanel(null);
                  setCheckOpen(false);
                  setTerminalShown(!terminalInFront);
                  setTerminalOpen(true);
                }}
              >
                <ViewerIcon name="terminal" />
                <span>Terminal</span>
              </button>
            )}
            <button
              type="button"
              className="rail-button"
              data-rail="late"
              aria-pressed={fullscreen}
              onClick={() => {
                if (document.fullscreenElement === shell.current) {
                  void document.exitFullscreen().catch(() => {});
                  return;
                }
                void shell.current
                  ?.requestFullscreen()
                  .then(() =>
                    (
                      navigator as Navigator & {
                        keyboard?: { lock?: () => Promise<void> };
                      }
                    ).keyboard?.lock?.(),
                  )
                  .catch(() => {});
              }}
            >
              <ViewerIcon name="fullscreen" />
              <span>{fullscreen ? "Exit full screen" : "Full screen"}</span>
            </button>
            {input && picture && (
              <button
                type="button"
                className="rail-button"
                data-rail="more"
                aria-expanded={panel === "more"}
                onClick={() => setPanel(panel === "more" ? null : "more")}
              >
                <ViewerIcon name="more" />
                <span>More</span>
              </button>
            )}
          </div>
        )}
        {panel === "display" && !ended && input && picture && (
          <DisplayPanel
            monitors={monitors}
            windows={appWindows.offered ? windowList : undefined}
            shownWindow={appWindows.shown}
            onMonitor={(next) => {
              beforeWindows.current = null;
              windows.close();
              showMonitor(next);
              closePanel();
            }}
            apart={windows.apart}
            {...(hasMouse && !bars.phone
              ? {
                  onApart: (display: number) => {
                    if (!windows.open(display)) {
                      setClipStatus("Allow pop-up windows for this site.");
                      return;
                    }
                    if (beforeWindows.current === null)
                      beforeWindows.current = monitors.all
                        ? "all"
                        : monitors.index;
                    if (!monitors.all || appWindows.shown !== null)
                      showMonitor("all");
                    closePanel();
                  },
                }
              : {})}
            // The choice is made: what was chosen should not lie under the panel.
            onWindow={(next) => {
              beforeWindows.current = null;
              windows.close();
              chooseWindow(next);
              closePanel();
            }}
            onClose={closePanel}
          />
        )}
        {panel === "tunnels" && !ended && showingDesktop && (
          <TunnelPanel
            tunnels={tunnels}
            ready={portsReady}
            onOpen={(host, port) => ports.open(host, port)}
            onCloseTunnel={(slot) => ports.close(slot)}
            onHide={() => {
              closePanel();
            }}
          />
        )}
        {panel === "connection" && !ended && (
          <ViewerPanel title="Connection" onClose={closePanel}>
            <LiveConnectionNumbers
              peer={() => connection.current?.measured() ?? null}
              video={() => video.current}
              trouble={trouble}
              firstFrameMs={came.current.first}
              reconnects={came.current.again}
              lastReconnectAt={came.current.at}
            >
              {trouble?.lessDataHelps && lessDataFix && (
                <PanelTool
                  icon="lessData"
                  label="Use less data"
                  on={false}
                  onClick={() => {
                    chooseLessData(true);
                    setLessData(true);
                  }}
                />
              )}
            </LiveConnectionNumbers>
          </ViewerPanel>
        )}
        {panel === "more" && !ended && input && picture && (
          <ViewerPanel title="More" onClose={closePanel}>
            {(soundOffered ||
              cameraOffered ||
              folderOffered ||
              printReady ||
              clipMode === "button" ||
              (clipMode === "auto" && clipAsks)) && <h3>This device</h3>}
            {soundOffered && (
              <PanelTool
                icon={soundOn ? "sound" : "mute"}
                label="Computer's sound"
                on={soundOn}
                onClick={toggleSound}
              />
            )}
            {cameraOffered && (
              <PanelTool
                icon="camera"
                label="My camera"
                note={cameraOn ? "The computer can use it" : undefined}
                on={cameraOn}
                onClick={() => void toggleCamera()}
              />
            )}
            {folderOffered && (
              <PanelTool
                icon="file"
                label="Share a folder"
                note={sharedFolder ?? undefined}
                on={sharedFolder !== null}
                onClick={() => void toggleFolder()}
              />
            )}
            {folderOffered && folderWriteOffered && sharedFolder === null && (
              <label className="panel-option">
                <input
                  type="checkbox"
                  checked={allowFolderChanges}
                  onChange={(event) =>
                    setAllowFolderChanges(event.currentTarget.checked)
                  }
                />
                <span>Let it change the files</span>
              </label>
            )}
            {(clipMode === "button" || (clipMode === "auto" && clipAsks)) && (
              <PanelTool
                icon="sendTo"
                label="Send clipboard"
                disabled={clipMode === "button" && permissionView.busy}
                onClick={() => void sendClipboard()}
              />
            )}
            {clipMode === "button" && (
              <PanelTool
                icon="copyFrom"
                label="Get clipboard"
                disabled={permissionView.busy}
                onClick={() => void getClipboard()}
              />
            )}
            {printReady && (
              <>
                <PanelTool
                  icon="print"
                  label="Print a file"
                  disabled={permissionView.busy}
                  onClick={() => void startPrint()}
                />
                <input
                  ref={printInput}
                  type="file"
                  hidden
                  onChange={(event) => {
                    void printFile(event.target.files?.[0]);
                    event.target.value = "";
                  }}
                />
              </>
            )}
            {(hasTouch || (relativeMouse && hasMouse)) && <h3>Pointer</h3>}
            {hasTouch && (
              <div
                className="panel-choice"
                role="radiogroup"
                aria-label="Touch"
              >
                {(["direct", "trackpad"] as const).map((mode) => (
                  <button
                    key={mode}
                    type="button"
                    role="radio"
                    aria-checked={touchMode === mode}
                    onClick={() => {
                      setTouchMode(mode);
                      saveViewPreferences(machineId, { touch: mode });
                    }}
                  >
                    {mode === "direct" ? "Tap to click" : "Trackpad"}
                  </button>
                ))}
              </div>
            )}
            {relativeMouse && hasMouse && (
              <PanelTool
                icon="pointerLock"
                label="Lock mouse"
                note="For games. Esc lets go."
                on={pointerLocked}
                onClick={() => {
                  video.current?.dispatchEvent(
                    new CustomEvent("beacon-pointer-lock", {
                      detail: !pointerLocked,
                    }),
                  );
                  closePanel();
                }}
              />
            )}
            {showingDesktop && <h3>The computer</h3>}
            {showingDesktop && (
              <PanelTool
                icon="privacy"
                label="Privacy"
                note="Hides its screens, blocks its keyboard and mouse"
                on={privacy}
                onClick={() => {
                  const next = !privacy;
                  video.current?.dispatchEvent(
                    new CustomEvent("beacon-privacy", { detail: next }),
                  );
                  setPrivacy(next);
                }}
              />
            )}
            {checkOffered && showingDesktop && (
              <PanelTool
                icon="check"
                label="Check"
                note="Finds what is wrong with it"
                onClick={() => {
                  closePanel();
                  setCheckOpen(true);
                }}
              />
            )}
            {portsOffered && showingDesktop && canTunnel() && (
              <PanelTool
                icon="tunnel"
                label="Tunnels"
                note="Use a port on its network"
                onClick={() => setPanel("tunnels")}
              />
            )}
            {portsOffered && showingDesktop && (
              <PanelTool
                icon="display"
                label="VNC"
                note="Another device's screen in its network"
                onClick={() => {
                  closePanel();
                  setTerminalShown(false);
                  setVncOpen(true);
                }}
              />
            )}
            {portsOffered && showingDesktop && (
              <PanelTool
                icon="display"
                label="Remote Desktop"
                note="Another Windows computer in its network"
                onClick={() => {
                  closePanel();
                  setTerminalShown(false);
                  setVncOpen(false);
                  setRdpOpen(true);
                }}
              />
            )}
            <h3>This connection</h3>
            {lessDataOffered && (
              <PanelTool
                icon="lessData"
                label="Use less data"
                note="Picture up to 8 MB a minute"
                on={lessData}
                onClick={() => {
                  chooseLessData(!lessData);
                  setLessData(!lessData);
                }}
              />
            )}
            <PanelTool
              icon="more"
              label="Details"
              note={trouble?.text ?? "Route, delay and quality"}
              onClick={() => setPanel("connection")}
            />
          </ViewerPanel>
        )}
        <div
          ref={stage}
          className={`viewer-stage ${zoom.zoomed ? "zoomed" : "fit"}`}
          // Drop files on the picture to send them, as in the desktop view.
          onDragOver={(event) => {
            if (files.current && showingDesktop) event.preventDefault();
          }}
          onDrop={(event) => {
            if (!files.current || !showingDesktop) return;
            event.preventDefault();
            sendDropped(event.dataTransfer);
          }}
        >
          <video
            ref={video}
            autoPlay
            muted
            playsInline
            poster={still ?? NO_POSTER}
            tabIndex={input && picture && !ended ? 0 : -1}
            aria-label={`${showingDesktop ? "Desktop" : "Windows sign-in screen"}. Shift+Escape stops control.`}
            onLoadedData={() => {
              if (!held.current) {
                held.current = performance.now();
                if (everShown.current) {
                  came.current.again += 1;
                  came.current.at = Date.now();
                } else came.current.first = held.current - came.current.asked;
              }
              everShown.current = true;
              setShown(true);
              if (connection.current?.canInput()) setPicture(true);
            }}
          />
          {hasTouch && input && picture && !ended && (
            <TouchPointer video={video} />
          )}
          {(!shown || ended) && (
            <div
              className={`viewer-placeholder${still ? " over-picture" : ""}`}
              role="status"
            >
              <span>{status}</span>
              {reason && <span className="viewer-reason">{reason}</span>}
              {homeOnly && !ended && <OwnNetworkNote />}
              {ended && !removed && !signal.aborted && filesWaiting(jobs) && (
                <span className="viewer-reason">{filesWaiting(jobs)}</span>
              )}
              {ended &&
                !removed &&
                identity?.state !== "changed" &&
                !signal.aborted && (
                  <button type="button" onClick={again}>
                    {movedAway ? "Go on here" : "Connect again"}
                  </button>
                )}
            </div>
          )}
          {needsPlay && !ended && (
            <button
              className="viewer-play"
              onClick={() => {
                void video.current
                  ?.play()
                  .then(() => setNeedsPlay(false))
                  .catch(() => setNeedsPlay(true));
              }}
            >
              Show screen
            </button>
          )}
          {vncInFront && !ended && (
            <Suspense fallback={null}>
              <VncPanel
                machineId={machineId}
                ready={portsReady}
                connect={connectPort}
                onClose={() => {
                  setVncOpen(false);
                  video.current?.focus({ preventScroll: true });
                }}
              />
            </Suspense>
          )}
          {rdpInFront && !ended && (
            <Suspense fallback={null}>
              <RdpPanel
                machineId={machineId}
                ready={portsReady}
                connect={connectPort}
                onClose={() => {
                  setRdpOpen(false);
                  video.current?.focus({ preventScroll: true });
                }}
              />
            </Suspense>
          )}
          {checkInFront && !ended && (
            <CheckPanel
              client={checkClient}
              onClose={() => {
                setCheckOpen(false);
                video.current?.focus({ preventScroll: true });
              }}
            />
          )}
          {terminalOpen && !ended && (
            <Suspense fallback={null}>
              <TerminalPanel
                machineId={machineId}
                client={terminalClient}
                hidden={!terminalInFront}
                finishAllowed={Boolean(
                  machine?.terminalFinish && machine.canTerminalFinish,
                )}
                onShowDesktop={() => {
                  setTerminalShown(false);
                  video.current?.focus({ preventScroll: true });
                }}
                onClose={() => {
                  setTerminalOpen(false);
                  video.current?.focus({ preventScroll: true });
                }}
              />
            </Suspense>
          )}
        </div>
        {filesOpen && !ended && (!filesAlone || filesInFront) && (
          <FileManager
            place={machineId}
            alone={
              filesAlone
                ? {
                    onShowDesktop: () => {
                      setFilesAlone(false);
                      setFilesOpen(false);
                      video.current?.focus({ preventScroll: true });
                    },
                    onEnd: close,
                  }
                : undefined
            }
            sender={() => files.current}
            canSend={fileReady}
            onAskToSend={
              permissionView.options.includes("files")
                ? () => permissions.current?.request("files")
                : undefined
            }
            drive={() => drive.current}
            hasDrive={driveReady}
            google={google}
            onAskForFolder={
              permissionView.options.includes("drive")
                ? () => permissions.current?.request("drive")
                : undefined
            }
            queue={queue}
            jobs={jobs}
            copies={copies}
            onClose={() => setFilesOpen(false)}
          />
        )}
      </div>
    </section>
  );
}
