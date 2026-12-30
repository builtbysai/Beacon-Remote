// Browser events become bounded physical-pixel input, only on an approved channel.
import { pointerScale } from "./TouchPointer.js";
import { isModifierCode, modifierChanges } from "./modifiers.js";
import { pasteSteps, type PasteInput } from "./paste.js";
import { lockScreenShape } from "./lock-screen.js";
import { TouchPad, type TouchAction, type TouchMode } from "./touch-input.js";
import { inputLatency } from "./input-latency.js";
import { directVideoSupported } from "./direct-video.js";
import { PenTracker, RealTouch } from "./real-touch.js";
import {
  signInInput,
  signInDisplay,
  signInCursor,
  signInEnded,
  signInIdle,
  signInWindows,
  signInAttentionReply,
  type SignInInputScope,
} from "./signin-input.js";

type CursorShape = {
  width: number;
  height: number;
  hotX: number;
  hotY: number;
  png: string;
};
/**
 * Draws the computer's pointer as this page's own cursor over the picture, so it follows the mouse with no network
 * round trip. `width`/`height`/hotspot are the pointer's real size on the computer's screen (the PNG may be smaller);
 * it is scaled to the picture's size here. Null hides it (hidden on the computer, or left in the picture).
 */
export async function localCursorStyle(
  shape: CursorShape | null,
  pictureWidth: number,
  desktopWidth: number,
): Promise<string> {
  if (!shape) return "none";
  const scale = pointerScale(
    shape,
    desktopWidth > 0 ? pictureWidth / desktopWidth : 1,
  );
  const image = new Image();
  image.src = `data:image/png;base64,${shape.png}`;
  try {
    await image.decode();
  } catch {
    return "none";
  }
  const target = document.createElement("canvas");
  target.width = Math.max(1, Math.min(128, Math.round(shape.width * scale)));
  target.height = Math.max(1, Math.min(128, Math.round(shape.height * scale)));
  const context = target.getContext("2d");
  if (!context) return "none";
  context.drawImage(image, 0, 0, target.width, target.height);
  const hotX = Math.min(target.width - 1, Math.round(shape.hotX * scale));
  const hotY = Math.min(target.height - 1, Math.round(shape.hotY * scale));
  return `url(${target.toDataURL("image/png")}) ${hotX} ${hotY}, default`;
}
const scans: Record<string, number> = {
  Escape: 0x01,
  Backspace: 0x0e,
  Tab: 0x0f,
  Enter: 0x1c,
  ControlLeft: 0x1d,
  ShiftLeft: 0x2a,
  ShiftRight: 0x36,
  AltLeft: 0x38,
  Space: 0x39,
  CapsLock: 0x3a,
  NumLock: 0x45,
  ScrollLock: 0x46,
  Minus: 0x0c,
  Equal: 0x0d,
  BracketLeft: 0x1a,
  BracketRight: 0x1b,
  Semicolon: 0x27,
  Quote: 0x28,
  Backquote: 0x29,
  Backslash: 0x2b,
  Comma: 0x33,
  Period: 0x34,
  Slash: 0x35,
  NumpadMultiply: 0x37,
  NumpadSubtract: 0x4a,
  NumpadAdd: 0x4e,
  NumpadDecimal: 0x53,
};
for (const [letters, first] of [
  ["QWERTYUIOP", 0x10],
  ["ASDFGHJKL", 0x1e],
  ["ZXCVBNM", 0x2c],
] as const)
  [...letters].forEach((letter, offset) => {
    scans[`Key${letter}`] = first + offset;
  });
"1234567890".split("").forEach((digit, offset) => {
  scans[`Digit${digit}`] = 2 + offset;
});
for (let n = 1; n <= 10; n++) scans[`F${n}`] = 0x3a + n;
scans.F11 = 0x57;
scans.F12 = 0x58;
scans.IntlBackslash = 0x56;
scans.NumpadEqual = 0x59;
scans.F13 = 0x64;
scans.F14 = 0x65;
scans.F15 = 0x66;
scans.IntlRo = 0x73;
scans.IntlYen = 0x7d;
/** Keys of the key row that wait for the next key instead of being pressed by themselves. */
export const WAITING_KEYS = new Set(["ControlLeft", "AltLeft", "ShiftLeft"]);
/** What the viewer's key row shows: whether the on-screen keyboard is in use, and which keys wait. */
export type ScreenKeys = { open: boolean; waiting: string[] };
/** The key a typed character is on, for a shortcut such as Ctrl+C. Undefined for characters without one. */
export function codeForCharacter(character: string): string | undefined {
  if (/^[a-z]$/i.test(character)) return `Key${character.toUpperCase()}`;
  if (/^[0-9]$/.test(character)) return `Digit${character}`;
  return (
    {
      " ": "Space",
      "\n": "Enter",
      "\t": "Tab",
      "-": "Minus",
      "=": "Equal",
      "+": "NumpadAdd",
      ",": "Comma",
      ".": "Period",
      "/": "Slash",
    } as Record<string, string>
  )[character];
}
const extended: Record<string, number> = {
  ControlRight: 0x1d,
  AltRight: 0x38,
  MetaLeft: 0x5b,
  MetaRight: 0x5c,
  ContextMenu: 0x5d,
  Insert: 0x52,
  Delete: 0x53,
  Home: 0x47,
  End: 0x4f,
  PageUp: 0x49,
  PageDown: 0x51,
  ArrowUp: 0x48,
  ArrowDown: 0x50,
  ArrowLeft: 0x4b,
  ArrowRight: 0x4d,
  NumpadEnter: 0x1c,
  NumpadDivide: 0x35,
  PrintScreen: 0x37,
};
[0x52, 0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x48, 0x49].forEach(
  (scan, n) => {
    scans[`Numpad${n}`] = scan;
  },
);

/**
 * Converts one browser wheel delta into Windows wheel units (WHEEL_DELTA = 120 is one notch). A typical
 * mouse notch is 100 CSS pixels in Chrome, so pixel deltas are scaled by 120/100 instead of being sent raw,
 * which under-scrolled ordinary wheels; line and page deltas map to notches directly.
 */
export function wheelUnits(delta: number, deltaMode: number): number {
  const perPixel = 1.2;
  const perLine = 120;
  const perPage = 120 * 24;
  const scale =
    deltaMode === 1 ? perLine : deltaMode === 2 ? perPage : perPixel;
  const units = Math.round(delta * scale);
  return Math.max(-32767, Math.min(32767, units));
}

/** Validates the computer's description of what is being controlled; null if it is not one. */
export function parseDisplay(raw: string): {
  id: string;
  width: number;
  height: number;
  platform?: string;
  latencyProbe?: boolean;
} | null {
  try {
    const data = JSON.parse(raw);
    if (
      data.type !== "display" ||
      (data.latencyProbe !== undefined &&
        typeof data.latencyProbe !== "boolean") ||
      typeof data.id !== "string" ||
      !data.id.length ||
      data.id.length > 80 ||
      !Number.isInteger(data.width) ||
      !Number.isInteger(data.height) ||
      Math.min(data.width, data.height) < 1 ||
      Math.max(data.width, data.height) > 32768
    )
      return null;
    return data;
  } catch {
    return null;
  }
}

export function physicalPoint(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
  videoWidth: number,
  videoHeight: number,
  width: number,
  height: number,
) {
  if (
    Math.min(rect.width, rect.height, videoWidth, videoHeight, width, height) <=
    0
  )
    return null;
  const scale = Math.min(rect.width / videoWidth, rect.height / videoHeight);
  const renderedWidth = videoWidth * scale,
    renderedHeight = videoHeight * scale;
  const x = clientX - rect.left - (rect.width - renderedWidth) / 2;
  const y = clientY - rect.top - (rect.height - renderedHeight) / 2;
  if (x < 0 || y < 0 || x >= renderedWidth || y >= renderedHeight) return null;
  // Match the even-pixel NV12 letterbox in the native encoder (pixels.rs).
  const fittedWidth =
    width * videoHeight > height * videoWidth
      ? videoWidth
      : Math.max(2, Math.floor((width * videoHeight) / height)) & ~1;
  const fittedHeight =
    width * videoHeight > height * videoWidth
      ? Math.max(2, Math.floor((height * videoWidth) / width)) & ~1
      : videoHeight;
  const offsetX = Math.floor((videoWidth - fittedWidth) / 2) & ~1;
  const offsetY = Math.floor((videoHeight - fittedHeight) / 2) & ~1;
  const sourceX = x / scale - offsetX;
  const sourceY = y / scale - offsetY;
  if (
    sourceX < 0 ||
    sourceY < 0 ||
    sourceX >= fittedWidth ||
    sourceY >= fittedHeight
  )
    return null;
  return {
    x: Math.min(width - 1, Math.floor((sourceX / fittedWidth) * width)),
    y: Math.min(height - 1, Math.floor((sourceY / fittedHeight) * height)),
  };
}

/** How long the old picture may still be on this screen once the new one has its size. */
const SETTLE = 200;

export function attachRemoteInput(
  channel: RTCDataChannel,
  sessionId: string,
  element: HTMLVideoElement,
  onState: (ready: boolean) => void,
  onFailure: (cause?: string) => void,
  touchMode: () => TouchMode = () => "trackpad",
  onNotice: (message: string) => void = () => undefined,
  onPlatform: (platform: "android" | "desktop") => void = () => undefined,
  signIn?: SignInInputScope,
  onInputLatency: (milliseconds: number | null) => void = () => undefined,
) {
  let display: { id: string; width: number; height: number } | null = null;
  let sequence = signIn ? 1 : 0,
    disposed = false,
    frame = 0;
  let encoded: { width: number; height: number } | null = null;
  // When the announced picture size, and the picture's own size, last changed.
  let encodedAt = 0,
    resizedAt = 0;
  element.addEventListener("resize", () => {
    resizedAt = performance.now();
  });
  // The pointer drawn here (one connection): whether the computer agreed to send it, and its latest shape.
  let localCursor = false;
  let cursorShape: CursorShape | null = null;
  let cursorGeneration = 0;
  // Every monitor at once (ADR 0068): the computer draws the pointer into the picture, so none is drawn here.
  let pictureCursor = false;
  let canShowAll = false;
  // The computer takes real touch (fingers as Windows touch input).
  let canTouch = false;
  // The computer answers latency pings on this channel (ADR 0071).
  let canPing = false;
  // The computer takes a pen (pressure, tilt, barrel, eraser).
  let canPen = false;
  // The computer takes relative mouse moves (a locked pointer, for games and 3D programs).
  let canRelative = false;
  // The computer shows one application window on request (roadmap M7), and the monitor shown before it.
  let canWindows = false;
  // The computer sends its sound on request (roadmap M5).
  let canSound = false;
  let canTerminal = false;
  let canPorts = false;
  let canCheck = false;
  let canLessData = false;
  let canPictureSpace = false;
  // The computer shows a shared folder as a drive (roadmap M4).
  let canFolder = false;
  // The computer can show this device's camera as its own (roadmap M6).
  let canCamera = false;
  let canFolderWrite = false;
  let monitorIndex = 0;
  const locked = () =>
    typeof document !== "undefined" && document.pointerLockElement === element;
  // A finger has no cursor on this screen: the page shows the pointer over the picture instead (TouchPointer).
  const showTouchPointer = (point: { x: number; y: number }) => {
    if (display)
      element.dispatchEvent(
        new CustomEvent("beacon-pointer", {
          detail: { x: point.x / display.width, y: point.y / display.height },
        }),
      );
  };
  const showCursor = () => {
    if (pictureCursor && element.style) {
      ++cursorGeneration;
      element.style.cursor = "crosshair";
      return;
    }
    if (!localCursor || !display || !element.style) return;
    const box = element.getBoundingClientRect();
    const aspect = display.width / Math.max(1, display.height);
    // A newer pointer replaces an older one that is still loading.
    const generation = ++cursorGeneration;
    void localCursorStyle(
      cursorShape,
      Math.min(box.width, box.height * aspect),
      display.width,
    ).then((style) => {
      if (generation === cursorGeneration && !disposed && element.style) {
        element.style.cursor = style;
        if (cursorShape && style === "none" && element.dataset)
          element.dataset.pointer = "undrawable";
      }
    });
  };
  const resizeCursor = () => showCursor();
  window.addEventListener("resize", resizeCursor);
  let wantLocalCursor = false;
  const askLocalCursor = () => {
    if (!wantLocalCursor || localCursor || !element.videoWidth) return;
    localCursor = true;
    send({ type: "local_cursor", on: true });
  };
  element.addEventListener("loadeddata", askLocalCursor);
  element.addEventListener("resize", askLocalCursor);
  // This page decodes frames itself: small ones may also come on their own channel, which is quicker (ADR 0071). Input
  // is dropped until the picture has the announced size, so ask then.
  let wantFastFrames = false;
  const askFastFrames = () => {
    if (
      !wantFastFrames ||
      !encoded ||
      element.videoWidth !== encoded.width ||
      element.videoHeight !== encoded.height
    )
      return;
    wantFastFrames = false;
    send({ type: "fast_frames" });
  };
  element.addEventListener("loadeddata", askFastFrames);
  element.addEventListener("resize", askFastFrames);
  let pending: Record<string, unknown> | null = null;
  let attention: {
    sequence: number;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;
  let attentionNext = 0;
  let attentionCooldown: ReturnType<typeof setTimeout> | undefined;
  // After the computer switched what it shows, the picture on this screen is still the old one for a moment. Pointer
  // input waits for the new one: aimed at the old picture it would act on the wrong display.
  let settling: ReturnType<typeof setInterval> | null = null;
  let lastMouse: { x: number; y: number } | null = null;
  const pointerInput = new Set([
    "move_pointer",
    "move_relative",
    "button",
    "scroll",
    "touch",
    "pen",
  ]);
  const settle = () => {
    const since = performance.now();
    if (settling) clearInterval(settling);
    settling = setInterval(() => {
      const ready =
        encoded !== null &&
        element.videoWidth === encoded.width &&
        element.videoHeight === encoded.height;
      const waited = performance.now() - since;
      if (!disposed && waited < (ready ? SETTLE : 3000)) return;
      if (settling) clearInterval(settling);
      settling = null;
      if (disposed || !display || !ready) return;
      // Put the computer's pointer on what is shown now: under the mouse, or in the middle for a finger.
      const at = (lastMouse &&
        physicalPoint(
          lastMouse.x,
          lastMouse.y,
          element.getBoundingClientRect(),
          element.videoWidth,
          element.videoHeight,
          display.width,
          display.height,
        )) || {
        x: Math.floor(display.width / 2),
        y: Math.floor(display.height / 2),
      };
      touchPad?.at(at);
      showTouchPointer(at);
      if (!locked())
        send({ type: "move_pointer", displayId: display.id, ...at });
    }, 30);
  };
  const send = (input: Record<string, unknown>) => {
    if (disposed || channel.readyState !== "open" || !display) return;
    if (settling && pointerInput.has(String(input.type))) return;
    if (signIn?.away?.()) return;
    if (signIn && !signIn.live()) {
      onFailure();
      return;
    }
    if (signIn) {
      if (!element.videoWidth || !element.videoHeight) return;
      if (
        !encoded ||
        element.videoWidth !== encoded.width ||
        element.videoHeight !== encoded.height
      ) {
        // Just after the computer announced a new picture size (its own resolution, another monitor), the picture
        // takes a moment to follow, on a slow line some seconds: a pointer is dropped rather than aimed with the old
        // size, and a key, which aims at nothing, goes on. A lasting mismatch ends it.
        // (The picture may also change size just before the announcement arrives.)
        if (
          !encoded ||
          performance.now() - Math.max(encodedAt, resizedAt) >= 8000
        ) {
          onFailure("picture-size");
          return;
        }
        if (pointerInput.has(String(input.type))) return;
      }
    }
    if (channel.bufferedAmount > 16384) {
      onFailure("input-full");
      return;
    }
    try {
      const sentSequence = sequence;
      channel.send(
        signIn
          ? signInInput(signIn, sequence++, input)
          : JSON.stringify({
              version: 1,
              sessionId,
              leaseId: sessionId,
              sequence: sequence++,
              input,
            }),
      );
      return sentSequence;
    } catch {
      onFailure("input-send");
    }
  };
  const flush = () => {
    if (pending) send(pending);
    pending = null;
    cancelAnimationFrame(frame);
    frame = 0;
  };
  let android = false;
  const latency = inputLatency(
    () => performance.now(),
    (id) => send({ type: "latency_ping", id }) !== undefined,
    (milliseconds) => {
      // The last samples, for the lab's latency run (numbers only).
      if (milliseconds !== null) {
        const samples = ((
          globalThis as { __beaconInputRtt?: number[] }
        ).__beaconInputRtt ??= []);
        samples.push(milliseconds);
        if (samples.length > 60) samples.shift();
      }
      onInputLatency(milliseconds);
    },
  );
  // Ctrl+V types the viewer's clipboard on the computer, paced under the channel's rate limit.
  const held = new Set<number>();
  const heldButtons = new Set<number>();
  const synthetic = new Set<number>();
  let composingText = false;
  let sink: HTMLTextAreaElement | null = null;
  // The key row beside the on-screen keyboard: Ctrl, Alt or Shift pressed there wait for the next key.
  const waiting = new Set<string>();
  const announceKeys = () =>
    element.dispatchEvent(
      new CustomEvent<ScreenKeys>("beacon-keys", {
        detail: {
          open: Boolean(sink) && document.activeElement === sink,
          waiting: [...waiting],
        },
      }),
    );
  const letGoWaiting = () => {
    if (!waiting.size) return;
    waiting.clear();
    announceKeys();
  };
  let pasting: PasteInput[] = [];
  let pasteGeneration = 0;
  const pasteTimer = setInterval(() => {
    const step = pasting.shift();
    if (step) send(step);
  }, 25);
  const paste = async () => {
    if (signIn) {
      onNotice("Clipboard is unavailable during Windows sign-in.");
      return;
    }
    const generation = ++pasteGeneration;
    pasting = [];
    const current = () =>
      generation === pasteGeneration &&
      !disposed &&
      channel.readyState === "open" &&
      !document.hidden;
    let text: string;
    try {
      text = await navigator.clipboard.readText();
    } catch {
      if (!current()) return;
      onNotice(
        "Allow clipboard access in your browser to paste to the computer.",
      );
      return;
    }
    // Browser permission UI can outlive focus, Stop or a later paste. Its
    // eventual result must never restart input after that intent was released.
    if (!current()) return;
    const { steps, truncated } = pasteSteps(text);
    if (!steps.length) return;
    if (truncated) onNotice("Only the first 4,000 characters were pasted.");
    pasting = steps;
  };
  // What is held here, forgotten: the computer lets go of its side by itself.
  const forget = () => {
    heldButtons.clear();
    touchPad?.release();
    realTouch.clear();
    onScreen.clear();
    penTracker.clear();
    fingers.clear();
    pending = null;
    cancelAnimationFrame(frame);
    frame = 0;
  };
  const release = () => {
    composingText = false;
    pasteGeneration++;
    pasting = [];
    held.clear();
    synthetic.clear();
    forget();
    send({ type: "release_all" });
  };
  // With the next picture. A page that lies behind a window of its own displays draws none.
  const soon = () => {
    if (typeof document !== "undefined" && document.hidden) flush();
    else if (!frame) frame = requestAnimationFrame(flush);
  };
  const move = (event: PointerEvent) => {
    if (!display) return false;
    lastMouse = { x: event.clientX, y: event.clientY };
    // A locked pointer moves by how far the mouse moved, not to where it is (the page's pointer stays put).
    if (signIn && canRelative && locked()) {
      const dx = Math.round(event.movementX);
      const dy = Math.round(event.movementY);
      if (!dx && !dy) return true;
      if (pending?.type !== "move_relative") {
        flush();
        pending = { type: "move_relative", dx: 0, dy: 0 };
      }
      const clamp = (value: number) => Math.max(-4096, Math.min(4096, value));
      pending.dx = clamp(Number(pending.dx) + dx);
      pending.dy = clamp(Number(pending.dy) + dy);
      soon();
      return true;
    }
    const point = physicalPoint(
      event.clientX,
      event.clientY,
      element.getBoundingClientRect(),
      element.videoWidth,
      element.videoHeight,
      display.width,
      display.height,
    );
    if (!point) return false;
    pending = { type: "move_pointer", displayId: display.id, ...point };
    soon();
    return true;
  };
  let touchPad: TouchPad | null = null;
  const fingers = new Set<number>();
  const apply = (actions: TouchAction[]) => {
    for (const action of actions) {
      if (action.type === "move" && display) {
        pending = {
          type: "move_pointer",
          displayId: display.id,
          x: action.x,
          y: action.y,
        };
        showTouchPointer(action);
        soon();
      } else {
        flush();
        send(action);
        if (action.type === "button" && action.down)
          element.dispatchEvent(new Event("beacon-pointer-press"));
      }
    }
  };
  // A finger or pen on the picture leaves an open on-screen keyboard open, to go on typing in the next field.
  const takeKeys = () => {
    if (!sink || document.activeElement !== sink) element.focus();
  };
  // Direct touch on a computer that takes real touch: fingers, not the mouse.
  const realTouch = new RealTouch();
  // A pen on a computer that takes one: the pen, not the mouse (whatever the touch mode).
  const penTracker = new PenTracker();
  const pen = (kind: "down" | "move" | "up" | "leave", event: PointerEvent) => {
    if (!display) return;
    event.preventDefault();
    if (kind === "down") takeKeys();
    const point = physicalPoint(
      event.clientX,
      event.clientY,
      element.getBoundingClientRect(),
      element.videoWidth,
      element.videoHeight,
      display.width,
      display.height,
    );
    const steps = penTracker.handle(
      kind,
      (event.buttons & 1) !== 0,
      point
        ? {
            ...point,
            pressure: event.pressure,
            tiltX: event.tiltX,
            tiltY: event.tiltY,
            barrel: (event.buttons & 2) !== 0,
            eraser: (event.buttons & 32) !== 0,
          }
        : null,
    );
    for (const step of steps)
      send({ type: "pen", displayId: display.id, ...step });
  };
  const penInUse = (event: PointerEvent) =>
    event.pointerType === "pen" && Boolean(signIn) && canPen;
  const onScreen = new Set<number>();
  let asTouch = false;
  const touch =
    (kind: "down" | "move" | "up" | "cancel") => (event: PointerEvent) => {
      if (event.pointerType === "mouse" || !display) return;
      lastMouse = null;
      // A finger that lands while the picture changes counts from its next touch.
      if (settling) {
        event.preventDefault();
        return;
      }
      // Decided when the first finger lands, so one gesture is never half touch and half mouse.
      if (kind === "down") {
        if (!onScreen.size)
          asTouch =
            Boolean(signIn) &&
            canTouch &&
            touchMode() === "direct" &&
            signIn?.fingersAsTouch?.() !== false;
        onScreen.add(event.pointerId);
      } else if (kind !== "move") onScreen.delete(event.pointerId);
      if (asTouch) {
        event.preventDefault();
        if (kind === "down") takeKeys();
        const point = physicalPoint(
          event.clientX,
          event.clientY,
          element.getBoundingClientRect(),
          element.videoWidth,
          element.videoHeight,
          display.width,
          display.height,
        );
        const contacts = realTouch.handle(kind, event.pointerId, point, {
          x: event.clientX,
          y: event.clientY,
        });
        const finger = contacts?.find((contact) => contact.id === 0);
        if (finger) {
          touchPad?.at(finger);
          showTouchPointer(finger);
          if (finger.phase === "down")
            element.dispatchEvent(new Event("beacon-pointer-press"));
        }
        if (contacts) send({ type: "touch", displayId: display.id, contacts });
        return;
      }
      if (!touchPad) {
        touchPad = new TouchPad({
          mode: touchMode,
          scale: () => {
            const rect = element.getBoundingClientRect();
            const fit = Math.min(
              rect.width / Math.max(1, element.videoWidth),
              rect.height / Math.max(1, element.videoHeight),
            );
            return fit > 0 && display
              ? display.width / (element.videoWidth * fit)
              : 1;
          },
          locate: (x, y) =>
            display
              ? physicalPoint(
                  x,
                  y,
                  element.getBoundingClientRect(),
                  element.videoWidth,
                  element.videoHeight,
                  display.width,
                  display.height,
                )
              : null,
          start: {
            x: Math.floor(display.width / 2),
            y: Math.floor(display.height / 2),
          },
          bounds: () => ({
            width: display?.width ?? 0,
            height: display?.height ?? 0,
          }),
        });
      }
      event.preventDefault();
      if (kind === "down") {
        takeKeys();
        fingers.add(event.pointerId);
      }
      if (kind === "up" || kind === "cancel") fingers.delete(event.pointerId);
      apply(
        touchPad.handle({
          kind,
          id: event.pointerId,
          time: event.timeStamp,
          x: event.clientX,
          y: event.clientY,
        }),
      );
    };
  const touchDown = touch("down");
  const touchMove = touch("move");
  const touchUp = touch("up");
  const touchCancel = touch("cancel");
  const buttons = ["left", "middle", "right"];
  const down = (event: PointerEvent) => {
    if (event.pointerType !== "mouse" || !buttons[event.button] || !move(event))
      return;
    event.preventDefault();
    element.focus();
    // A press handed on from a display's own window is held there.
    if (event.isTrusted) element.setPointerCapture(event.pointerId);
    flush();
    if (
      send({ type: "button", button: buttons[event.button], down: true }) !==
      undefined
    )
      heldButtons.add(event.button);
  };
  const up = (event: PointerEvent) => {
    if (event.pointerType !== "mouse" || !buttons[event.button]) return;
    event.preventDefault();
    move(event);
    flush();
    send({ type: "button", button: buttons[event.button], down: false });
    heldButtons.delete(event.button);
    if (event.buttons === 0 && element.hasPointerCapture(event.pointerId))
      element.releasePointerCapture(event.pointerId);
  };
  const wheel = (event: WheelEvent) => {
    if (!display || document.activeElement !== element) return;
    event.preventDefault();
    flush();
    send({
      type: "scroll",
      horizontal: wheelUnits(event.deltaX, event.deltaMode),
      vertical: wheelUnits(-event.deltaY, event.deltaMode),
    });
  };
  const key = (event: KeyboardEvent, textMode = false) => {
    // Shift+Escape gives the keyboard and mouse back to this computer; plain Escape goes to the remote one like any key.
    if (event.code === "Escape" && event.shiftKey) {
      event.preventDefault();
      event.stopPropagation();
      release();
      (event.currentTarget as HTMLElement | null)?.blur();
      return;
    }
    const scan = scans[event.code] ?? extended[event.code];
    if (event.isComposing) return;
    // A character without a key: the Windows touch keyboard, its emoji and text expanders send those.
    if (
      !event.code &&
      Array.from(event.key).length === 1 &&
      !event.ctrlKey &&
      !event.metaKey
    ) {
      event.preventDefault();
      event.stopPropagation();
      if (event.type !== "keydown") return;
      flush();
      // At once, so that it stays in order with the keys around it.
      for (const step of pasteSteps(event.key).steps) send(step);
      return;
    }
    if (!scan) return;
    event.preventDefault();
    event.stopPropagation();
    flush();
    if (
      event.type === "keydown" &&
      event.code === "KeyV" &&
      (event.ctrlKey || event.metaKey) &&
      !event.altKey &&
      !event.shiftKey
    ) {
      // A replaced paste may have Enter/Tab held between paced steps. Release
      // those too, so cancelled clipboard UI cannot strand a key or modifier.
      release();
      void paste();
      return;
    }
    const heldCode = scan | (event.code in extended ? 0x100 : 0);
    const sendKey = (code: number, down: boolean) => {
      const input = {
        type: "key" as const,
        scanCode: code & 0xff,
        extended: code > 0xff,
        down,
      };
      // Enter and navigation in the text field must follow queued text.
      if (textMode) pasting.push(input);
      else send(input);
    };
    if (!isModifierCode(heldCode)) {
      // Line the computer's modifiers up with this event's flags before the key itself.
      for (const change of modifierChanges(held, {
        ctrl: event.ctrlKey,
        shift: event.shiftKey,
        alt: event.altKey,
        meta: event.metaKey,
      })) {
        sendKey(change.code, change.down);
        if (change.down) {
          held.add(change.code);
          synthetic.add(change.code);
        } else held.delete(change.code);
      }
    }
    if (event.type === "keydown") held.add(heldCode);
    else held.delete(heldCode);
    if (event.type === "keyup" && !isModifierCode(heldCode)) {
      // A modifier added only to match this event's flags ends with the key.
      sendKey(heldCode, false);
      for (const code of synthetic) {
        sendKey(code, false);
        held.delete(code);
      }
      synthetic.clear();
      return;
    }
    sendKey(heldCode, event.type === "keydown");
  };
  // The Keyboard action gives local layouts, IMEs and soft keyboards a text
  // field. The video keeps its separate physical scan-code path.
  const textFocused = () =>
    !disposed &&
    !document.hidden &&
    document.hasFocus() &&
    document.activeElement === sink;
  // What the phone's keyboard is still composing, and how much of it was sent already.
  let composed = "";
  let composedSent = 0;
  const typed = (text: string) => {
    if (!textFocused() || !text) return;
    if (waiting.size) {
      const [first = "", ...rest] = Array.from(text);
      const code = codeForCharacter(first);
      if (code) {
        pressWaiting(code);
        typed(rest.join(""));
        return;
      }
      letGoWaiting();
    }
    const { steps } = pasteSteps(text);
    pasting.push(...steps);
  };
  const sendComposed = () => {
    typed(composed.slice(composedSent));
    composedSent = composed.length;
  };
  /** One key, pressed and let go, with whatever waits on the key row. In turn with the text typed before it. */
  const pressWaiting = (code: string) => {
    const scan = scans[code] ?? extended[code];
    if (!scan) return;
    if (code === "KeyV" && waiting.size === 1 && waiting.has("ControlLeft")) {
      letGoWaiting();
      void paste();
      return;
    }
    const step = (key: string, down: boolean) => ({
      type: "key" as const,
      scanCode: scans[key] ?? extended[key]!,
      extended: key in extended,
      down,
    });
    const modifiers = [...waiting];
    flush();
    pasting.push(
      ...modifiers.map((key) => step(key, true)),
      step(code, true),
      step(code, false),
      ...modifiers.reverse().map((key) => step(key, false)),
    );
    letGoWaiting();
  };
  const screenKey = (event: Event) => {
    const code = (event as CustomEvent<string>).detail;
    if (!display || !textFocused()) return;
    if (!WAITING_KEYS.has(code)) {
      sendComposed();
      pressWaiting(code);
      return;
    }
    // What was typed before Ctrl is not part of the shortcut.
    sendComposed();
    if (!waiting.delete(code)) waiting.add(code);
    announceKeys();
  };
  const textKey = (event: KeyboardEvent) => {
    if (!textFocused()) return;
    if (
      waiting.size &&
      event.type === "keydown" &&
      !event.isComposing &&
      ["Enter", "Backspace", "Tab", "Delete"].includes(event.code)
    ) {
      event.preventDefault();
      event.stopPropagation();
      pressWaiting(event.code);
      return;
    }
    if (event.code === "Escape") {
      key(event);
      return;
    }
    if (
      composingText ||
      event.isComposing ||
      event.key === "Dead" ||
      event.key === "Process"
    )
      return;
    // Modifier flags on a shortcut synthesize the needed remote modifier.
    // Standalone local modifiers belong to the browser's text composition.
    const scan = scans[event.code] ?? extended[event.code];
    if (scan && isModifierCode(scan | (event.code in extended ? 0x100 : 0)))
      return;
    if (
      Array.from(event.key).length === 1 &&
      ((!event.ctrlKey && !event.metaKey && !event.altKey) ||
        event.getModifierState("AltGraph"))
    )
      return;
    key(event, true);
  };
  const openKeyboard = () => {
    if (!display) return;
    // Pressed again, it closes.
    if (sink && document.activeElement === sink) {
      sink.blur();
      return;
    }
    if (!sink) {
      // A textarea with every helper off, so the phone offers no autofill or suggestions for it.
      sink = document.createElement("textarea");
      sink.setAttribute("aria-label", "Type to the remote computer");
      sink.setAttribute("autocorrect", "off");
      sink.setAttribute("autocomplete", "off");
      sink.setAttribute("data-lpignore", "true");
      sink.rows = 1;
      sink.autocapitalize = "off";
      sink.spellcheck = false;
      sink.style.cssText =
        "position:fixed;left:0;bottom:0;width:1px;height:1px;opacity:0;border:0;padding:0";
      sink.addEventListener("keydown", textKey);
      sink.addEventListener("keyup", textKey);
      sink.addEventListener("compositionstart", () => {
        composingText = textFocused();
        composed = "";
        composedSent = 0;
      });
      sink.addEventListener("compositionupdate", (event) => {
        if (!composingText) return;
        composed = event.data;
        // With Ctrl waiting, the next letter is a shortcut now, not at the end of the word.
        if (waiting.size) sendComposed();
      });
      sink.addEventListener("beforeinput", (event) => {
        // Composition (predictive text, IME) is sent once it is committed.
        if (
          event.inputType === "insertText" &&
          event.data &&
          !event.isComposing &&
          !composingText
        ) {
          event.preventDefault();
          typed(event.data);
        }
      });
      sink.addEventListener("compositionend", (event) => {
        const active = composingText;
        composingText = false;
        if (active) {
          composed = event.data;
          sendComposed();
        }
        composed = "";
        composedSent = 0;
        if (sink) sink.value = "";
      });
      sink.addEventListener("focus", announceKeys);
      sink.addEventListener("blur", () => {
        waiting.clear();
        release();
        announceKeys();
      });
      (element.parentElement ?? document.body).appendChild(sink);
    }
    sink.focus();
  };
  const context = (event: Event) => {
    if (display) event.preventDefault();
  };
  const visibility = () => {
    if (document.hidden) release();
  };
  // Copy from the computer: the viewer asks, the computer answers once with its clipboard text, and
  // that text goes to this browser's clipboard. Nothing is sent unasked.
  let awaitingClipboard: ReturnType<typeof setTimeout> | null = null;
  // An image follows the text reply, so it is accepted for a while after a request (or any time in Automatic).
  let imageUntil = 0;
  let incomingImage: { mime: string; parts: string[]; length: number } | null =
    null;
  const IMAGE_LIMIT = 1_500_000;
  const requestClipboard = () => {
    if (signIn) return;
    if (!display || awaitingClipboard) return;
    imageUntil = Date.now() + 30_000;
    awaitingClipboard = setTimeout(() => {
      awaitingClipboard = null;
      onNotice("The computer did not answer. Try again.");
    }, 4000);
    send({ type: "clipboard_read" });
  };
  const receiveClipboard = async (data: unknown) => {
    const reply = data as {
      type?: unknown;
      text?: unknown;
      truncated?: unknown;
      unavailable?: unknown;
      html?: unknown;
      file?: unknown;
    };
    // A reply nobody asked for is accepted only while the phone's own setting is Automatic.
    const asked = awaitingClipboard !== null;
    if (
      (!asked && clipboardMode !== "auto") ||
      reply.type !== "clipboard" ||
      typeof reply.text !== "string" ||
      reply.text.length > 32768 ||
      (reply.html !== undefined &&
        (typeof reply.html !== "string" || reply.html.length > 32768))
    )
      throw new Error();
    if (awaitingClipboard) clearTimeout(awaitingClipboard);
    awaitingClipboard = null;
    if (reply.file === true && !reply.text) {
      // A copied file arrives through the files channel as an offer to save.
      if (asked)
        onNotice("The phone offered the copied file. Use Save to keep it.");
      return;
    }
    if (reply.unavailable === true || !reply.text) {
      if (asked)
        onNotice(
          clipboardMode === "off"
            ? "Clipboard sharing is turned off on the device."
            : "Nothing to copy. A phone shares its clipboard only while Beacon is open on it.",
        );
      return;
    }
    try {
      // Formatted text goes in as formatted text where the browser allows it, with the plain text beside it.
      const Item = (globalThis as { ClipboardItem?: typeof ClipboardItem })
        .ClipboardItem;
      if (typeof reply.html === "string" && reply.html && Item) {
        await navigator.clipboard.write([
          new Item({
            "text/plain": new Blob([reply.text], { type: "text/plain" }),
            "text/html": new Blob([reply.html], { type: "text/html" }),
          }),
        ]);
      } else {
        await navigator.clipboard.writeText(reply.text);
      }
      // What the browser now holds came from the device; sending it straight back would be a loop.
      lastSentClipboard = reply.text;
      if (asked)
        onNotice(
          reply.truncated
            ? "Copied the start of the computer's clipboard."
            : "Copied from the computer.",
        );
    } catch {
      if (asked)
        onNotice(
          "Allow clipboard access in your browser to copy from the computer.",
        );
    }
  };
  // Send to the device: the browser's clipboard text goes to the device's clipboard, in pieces small enough
  // for the channel. Button: only when pressed. Automatic: also when this page gets focus. Off: never.
  const CLIPBOARD_PIECE = 300;
  const CLIPBOARD_LIMIT = 8000;
  const CLIPBOARD_HTML_LIMIT = 6000;
  let clipboardMode: "off" | "button" | "auto" = "button";
  let lastSentClipboard = "";
  let lastSentImage = "";
  const readClipboardImage = async (): Promise<Blob | null> => {
    try {
      const items = await navigator.clipboard.read?.();
      for (const item of items ?? [])
        if (item.types.includes("image/png"))
          return await item.getType("image/png");
    } catch {
      return null;
    }
    return null;
  };
  const sendClipboardImage = async (image: Blob, explicit: boolean) => {
    if (image.size > IMAGE_LIMIT) {
      if (explicit) onNotice("That image is larger than 1.5 MB.");
      return;
    }
    const bytes = new Uint8Array(await image.arrayBuffer());
    let binary = "";
    for (let at = 0; at < bytes.length; at += 0x8000)
      binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
    const encoded = btoa(binary);
    for (let at = 0; at < encoded.length; at += 1000) {
      if (disposed || channel.readyState !== "open") return;
      send({
        type: "clipboard_write",
        kind: "image",
        mime: "image/png",
        text: encoded.slice(at, at + 1000),
        more: at + 1000 < encoded.length,
      });
      // Stay well under the channel's rate limit.
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    lastSentImage = `${image.size}`;
    if (explicit) onNotice("Sent the image to the device.");
  };
  const receiveClipboardImage = async (reply: {
    type?: unknown;
    text?: unknown;
    more?: unknown;
    mime?: unknown;
    size?: unknown;
  }) => {
    if (clipboardMode === "off") return;
    if (reply.type === "clipboard_image_start") {
      const size = Number(reply.size);
      if (
        (Date.now() > imageUntil && clipboardMode !== "auto") ||
        typeof reply.mime !== "string" ||
        !/^image\/(png|jpeg|webp|gif)$/.test(reply.mime) ||
        !Number.isSafeInteger(size) ||
        size <= 0 ||
        size > IMAGE_LIMIT
      ) {
        incomingImage = null;
        return;
      }
      incomingImage = { mime: reply.mime, parts: [], length: 0 };
      return;
    }
    if (!incomingImage || typeof reply.text !== "string") return;
    incomingImage.length += reply.text.length;
    if (incomingImage.length > 2_100_000) {
      incomingImage = null;
      return;
    }
    incomingImage.parts.push(reply.text);
    if (reply.more === true) return;
    const done = incomingImage;
    incomingImage = null;
    try {
      const binary = atob(done.parts.join(""));
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index++)
        bytes[index] = binary.charCodeAt(index);
      const Item = (globalThis as { ClipboardItem?: typeof ClipboardItem })
        .ClipboardItem;
      if (!Item || done.mime !== "image/png") {
        onNotice("This browser can only copy PNG images.");
        return;
      }
      await navigator.clipboard.write([
        new Item({ "image/png": new Blob([bytes], { type: "image/png" }) }),
      ]);
      lastSentImage = `${bytes.length}`;
      onNotice("Copied the image from the device.");
    } catch {
      onNotice("Allow clipboard access in your browser to copy the image.");
    }
  };
  const pushClipboard = async (explicit: boolean) => {
    if (signIn || !display || disposed) return;
    if (clipboardMode === "off") {
      if (explicit) onNotice("Clipboard sharing is turned off on the device.");
      return;
    }
    let text: string;
    try {
      text = await navigator.clipboard.readText();
    } catch {
      if (explicit)
        onNotice(
          "Allow clipboard access in your browser to send to the device.",
        );
      return;
    }
    if (disposed || channel.readyState !== "open") return;
    const image = await readClipboardImage();
    if (image) {
      if (explicit || `${image.size}` !== lastSentImage)
        await sendClipboardImage(image, explicit);
      return;
    }
    if (!text) {
      if (explicit) onNotice("Your clipboard has no text to send.");
      return;
    }
    if (!explicit && text === lastSentClipboard) return;
    // Formatted text, when the browser has it beside the plain text. Optional and bounded.
    let html = "";
    try {
      const items = await navigator.clipboard.read?.();
      for (const item of items ?? [])
        if (item.types.includes("text/html"))
          html = await (await item.getType("text/html")).text();
    } catch {
      html = "";
    }
    if (disposed || channel.readyState !== "open") return;
    if (html && html.length <= CLIPBOARD_HTML_LIMIT) {
      const parts = Array.from(html).filter((character) => {
        const code = character.codePointAt(0)!;
        return (
          character === "\n" ||
          character === "\t" ||
          (code >= 32 && !(code >= 127 && code <= 159))
        );
      });
      for (let at = 0; at < parts.length; at += CLIPBOARD_PIECE)
        send({
          type: "clipboard_write",
          kind: "html",
          text: parts.slice(at, at + CLIPBOARD_PIECE).join(""),
          more: at + CLIPBOARD_PIECE < parts.length,
        });
    }
    const characters = Array.from(text.replace(/\r\n?/g, "\n")).filter(
      (character) => {
        const code = character.codePointAt(0)!;
        return (
          character === "\n" ||
          character === "\t" ||
          (code >= 32 && !(code >= 127 && code <= 159))
        );
      },
    );
    const sent = characters.slice(0, CLIPBOARD_LIMIT);
    for (let at = 0; at < sent.length; at += CLIPBOARD_PIECE)
      send({
        type: "clipboard_write",
        text: sent.slice(at, at + CLIPBOARD_PIECE).join(""),
        more: at + CLIPBOARD_PIECE < sent.length,
        // Pressed, not synced by itself: it also goes into the text field that has the cursor.
        paste: explicit,
      });
    lastSentClipboard = text;
    if (explicit)
      onNotice(
        characters.length > CLIPBOARD_LIMIT
          ? "Sent the start of your clipboard to the device."
          : "Sent to the device.",
      );
  };
  const pushClipboardByButton = () => void pushClipboard(true);
  const pushClipboardOnFocus = () => {
    if (clipboardMode === "auto" && !document.hidden) void pushClipboard(false);
  };
  window.addEventListener("focus", pushClipboardOnFocus);
  channel.onmessage = (event) => {
    if (signIn) {
      if (
        !disposed &&
        signIn.live() &&
        display &&
        typeof event.data === "string" &&
        // Everything else (the pointer, a latency answer, a new display) keeps arriving while this answer is awaited.
        event.data.includes('"type":"secure-attention"')
      ) {
        // Too late: the person was already told that it could not be confirmed.
        if (!attention) return;
        const reply = signInAttentionReply(
          event.data,
          signIn,
          attention.sequence,
        );
        if (!reply) {
          onFailure();
          return;
        }
        clearTimeout(attention.timer);
        attention = null;
        attentionNext = performance.now() + 2000;
        attentionCooldown = setTimeout(
          () => signIn.attentionState?.(false),
          2000,
        );
        onNotice(
          reply.status === "requested"
            ? "Ctrl+Alt+Delete requested."
            : reply.status === "policy-unavailable"
              ? "This computer’s Windows policy does not allow remote Ctrl+Alt+Delete."
              : "Ctrl+Alt+Delete is unavailable. Try again.",
        );
        return;
      }
      if (disposed || !signIn.live() || typeof event.data !== "string") {
        onFailure("input-late");
        return;
      }
      // The owner's application windows, answering this page's request (roadmap M7).
      if (display && canWindows && event.data.includes('"type":"windows"')) {
        const windows = signInWindows(event.data, signIn);
        if (!windows) {
          onFailure("input-windows");
          return;
        }
        element.dispatchEvent(
          new CustomEvent("beacon-window-list", { detail: windows }),
        );
        return;
      }
      // A latency ping answered (ADR 0071): only for this connection's lease, and only an id this page sent.
      if (display && canPing && event.data.includes('"type":"latency_pong"')) {
        let pong: { leaseId?: unknown; id?: unknown } | null;
        try {
          pong = JSON.parse(event.data);
        } catch {
          pong = null;
        }
        if (
          !pong ||
          pong.leaseId !== signIn.leaseId ||
          !latency.receive(pong.id)
        )
          onFailure("input-pong");
        return;
      }
      // The computer says why it is ending the connection: the view explains instead of waiting for a desktop.
      if (display && event.data.includes('"type":"ended"')) {
        const reason = signInEnded(event.data, signIn);
        if (reason)
          element.dispatchEvent(
            new CustomEvent("beacon-ended", { detail: reason }),
          );
        return;
      }
      // Nobody used this connection for a while: the view asks whether someone is still there.
      if (display && event.data.includes('"type":"idle"')) {
        const seconds = signInIdle(event.data, signIn);
        if (seconds !== null)
          element.dispatchEvent(
            new CustomEvent("beacon-idle", { detail: seconds }),
          );
        return;
      }
      // The pointer this page draws itself (only after the computer offered it and this page asked).
      if (display && localCursor && event.data.includes('"type":"cursor"')) {
        // A pointer this page cannot use (too large, unexpected) is left out, never fatal: hide ours, carry on.
        const cursor = signInCursor(event.data, signIn);
        cursorShape = cursor ? cursor.shape : null;
        element.dispatchEvent(
          new CustomEvent("beacon-pointer-shape", {
            detail: cursorShape && {
              ...cursorShape,
              desktopWidth: display.width,
            },
          }),
        );
        // What the last pointer message was (for diagnostics): a shape, hidden, or refused.
        if (element.dataset)
          element.dataset.pointer = cursor
            ? cursor.shape
              ? "shape"
              : "hidden"
            : "refused";
        showCursor();
        return;
      }
      const next = signInDisplay(event.data, signIn);
      // Only one display message, unless the computer reports several monitors: then it repeats it after a switch.
      if (!next || (display && next.monitors === undefined)) {
        onFailure("input-message");
        return;
      }
      const switched = display !== null;
      const another =
        display !== null &&
        (display.id !== next.id ||
          encoded?.width !== next.encodedWidth ||
          encoded.height !== next.encodedHeight);
      if (
        !encoded ||
        encoded.width !== next.encodedWidth ||
        encoded.height !== next.encodedHeight
      )
        encodedAt = performance.now();
      encoded = { width: next.encodedWidth, height: next.encodedHeight };
      display = next;
      canShowAll = next.canShowAll === true;
      canTouch = next.touch === true;
      canPing = next.latencyPing === true;
      canPen = next.pen === true;
      canWindows = next.appWindows === true;
      if (canFolder !== (next.shareFolder === true)) {
        canFolder = next.shareFolder === true;
        element.dispatchEvent(
          new CustomEvent("beacon-folder-offered", { detail: canFolder }),
        );
      }
      if (canCamera !== (next.camera === true)) {
        canCamera = next.camera === true;
        element.dispatchEvent(
          new CustomEvent("beacon-camera-offered", { detail: canCamera }),
        );
      }
      if (canFolderWrite !== (next.shareFolderWrite === true)) {
        canFolderWrite = next.shareFolderWrite === true;
        element.dispatchEvent(
          new CustomEvent("beacon-folder-write-offered", {
            detail: canFolderWrite,
          }),
        );
      }
      if (canTerminal !== (next.terminal === true)) {
        canTerminal = next.terminal === true;
        element.dispatchEvent(
          new CustomEvent("beacon-terminal-offered", { detail: canTerminal }),
        );
      }
      if (canPorts !== (next.ports === true)) {
        canPorts = next.ports === true;
        element.dispatchEvent(
          new CustomEvent("beacon-ports-offered", { detail: canPorts }),
        );
      }
      if (canCheck !== (next.check === true)) {
        canCheck = next.check === true;
        element.dispatchEvent(
          new CustomEvent("beacon-check-offered", { detail: canCheck }),
        );
      }
      if (canLessData !== (next.lessData === true)) {
        canLessData = next.lessData === true;
        element.dispatchEvent(
          new CustomEvent("beacon-less-data-offered", { detail: canLessData }),
        );
      }
      canPictureSpace = next.pictureSpace === true;
      if (canSound !== (next.sound === true)) {
        canSound = next.sound === true;
        element.dispatchEvent(
          new CustomEvent("beacon-sound-offered", { detail: canSound }),
        );
      }
      if (next.appWindow == null) monitorIndex = next.monitor ?? 0;
      element.dispatchEvent(
        new CustomEvent("beacon-app-windows", {
          detail: { offered: canWindows, shown: next.appWindow ?? null },
        }),
      );
      if (canRelative !== (next.relativeMouse === true)) {
        canRelative = next.relativeMouse === true;
        element.dispatchEvent(
          new CustomEvent("beacon-relative-mouse", { detail: canRelative }),
        );
      }
      // Every monitor at once: the pointer is in the picture; this page marks the mouse with a small crosshair.
      pictureCursor = next.allMonitors === true;
      if (next.monitors !== undefined)
        element.dispatchEvent(
          new CustomEvent("beacon-monitors", {
            detail: {
              count: next.monitors,
              index: next.monitor ?? 0,
              all: next.allMonitors === true,
              canShowAll,
              ...(next.screens ? { screens: next.screens } : {}),
            },
          }),
        );
      if (switched) {
        askFastFrames();
        showCursor();
        if (another) {
          forget();
          settle();
        }
        return;
      }
      onPlatform("desktop");
      onState(true);
      send({ type: "keep_alive" });
      wantFastFrames = next.fastFrames === true && directVideoSupported();
      askFastFrames();
      // Draw the pointer here, at the mouse, instead of waiting for it in the picture (asked once the picture has
      // its size: input before that is not sent).
      wantLocalCursor = Boolean(next.localCursor);
      askLocalCursor();
      showTouchPointer({ x: next.width / 2, y: next.height / 2 });
      return;
    }
    if (
      display &&
      typeof event.data === "string" &&
      event.data.length <= 120_000
    ) {
      try {
        const reply: unknown = JSON.parse(event.data);
        // Display geometry can change during a live session. Only clipboard
        // replies belong to the pending clipboard request; later display
        // messages must reach the validation and remapping below.
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "clipboard"
        ) {
          void receiveClipboard(reply).catch(() => onFailure());
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          (reply.type === "clipboard_image_start" ||
            reply.type === "clipboard_image")
        ) {
          void receiveClipboardImage(reply as Record<string, unknown>).catch(
            () => onFailure(),
          );
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "lockscreen"
        ) {
          const shape = lockScreenShape(reply);
          if (!shape) {
            onFailure();
            return;
          }
          element.dispatchEvent(
            new CustomEvent("beacon-lockscreen", { detail: shape }),
          );
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "unlock"
        ) {
          const state = (reply as { state?: unknown }).state;
          if (typeof state !== "string" || state.length > 16) {
            onFailure();
            return;
          }
          element.dispatchEvent(
            new CustomEvent("beacon-unlock", { detail: state }),
          );
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "own_screen"
        ) {
          onNotice("Beacon's own screens answer only to a hand on the device.");
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "lock"
        ) {
          const locked = (reply as { locked?: unknown }).locked;
          if (typeof locked !== "boolean") {
            onFailure();
            return;
          }
          element.dispatchEvent(
            new CustomEvent("beacon-lock", {
              detail: {
                locked,
                dark: (reply as { dark?: unknown }).dark === true,
              },
            }),
          );
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "talk"
        ) {
          const state = (reply as { state?: unknown }).state;
          if (typeof state !== "string" || state.length > 16) {
            onFailure();
            return;
          }
          element.dispatchEvent(
            new CustomEvent("beacon-talk", { detail: state }),
          );
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "chat"
        ) {
          const text = (reply as { text?: unknown }).text;
          if (typeof text !== "string" || text.length > 300) {
            onFailure();
            return;
          }
          element.dispatchEvent(
            new CustomEvent("beacon-chat", { detail: text }),
          );
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "latency_pong"
        ) {
          if (!latency.receive((reply as { id?: unknown }).id)) onFailure();
          return;
        }
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          reply.type === "clipboard_mode"
        ) {
          const mode = (reply as { mode?: unknown }).mode;
          if (mode !== "off" && mode !== "button" && mode !== "auto") {
            onFailure();
            return;
          }
          clipboardMode = mode;
          element.dispatchEvent(
            new CustomEvent("beacon-clipboard-mode", { detail: mode }),
          );
          pushClipboardOnFocus();
          return;
        }
        // A newer phone or computer may say things this page does not know yet. Ignore them instead of ending the
        // session; only a message that is not even shaped like one (below) is a failure.
        if (
          reply !== null &&
          typeof reply === "object" &&
          "type" in reply &&
          typeof reply.type === "string" &&
          reply.type !== "display"
        )
          return;
      } catch {
        onFailure();
        return;
      }
    }
    if (disposed || typeof event.data !== "string" || event.data.length > 512) {
      onFailure();
      return;
    }
    const next = parseDisplay(event.data);
    if (!next) {
      onFailure();
      return;
    }
    // The first message says what is being controlled. A later one (a phone turned sideways, a monitor that changed
    // resolution) replaces its size, so pointer positions keep landing where they should.
    const first = !display;
    display = next;
    if (!first) return;
    // Older Android hosts count unknown commands as user activity. Probe only
    // endpoints that explicitly advertise support, so diagnostics cannot keep them idle-online.
    android =
      !signIn && next.platform === "android" && next.latencyProbe === true;
    onPlatform(next.platform === "android" ? "android" : "desktop");
    // Ask the browser to deliver Alt+Tab, Win and similar keys to the remote computer while it
    // is full screen. Unsupported browsers keep their own shortcuts; Ctrl+Alt+Del cannot be sent.
    void (
      navigator as Navigator & { keyboard?: { lock?: () => Promise<void> } }
    ).keyboard
      ?.lock?.()
      .catch(() => undefined);
    onState(true);
    send({ type: "keep_alive" });
    // Only a phone knows this message; it answers with its clipboard setting. A host that never hears
    // it (every older one) stays silent about the clipboard, so older and newer pieces keep working together.
    if (next.platform === "android") send({ type: "clipboard_hello" });
  };
  channel.onclose = () => {
    onState(false);
    onFailure("input-closed");
  };
  channel.onerror = () => onFailure("input-error");
  const pointerMove = (event: PointerEvent) =>
    penInUse(event)
      ? pen("move", event)
      : event.pointerType === "mouse"
        ? move(event)
        : touchMove(event);
  const pointerDown = (event: PointerEvent) =>
    penInUse(event)
      ? pen("down", event)
      : event.pointerType === "mouse"
        ? down(event)
        : touchDown(event);
  const pointerUp = (event: PointerEvent) =>
    penInUse(event)
      ? pen("up", event)
      : event.pointerType === "mouse"
        ? up(event)
        : touchUp(event);
  const pointerCancel = (event: PointerEvent) =>
    penInUse(event)
      ? pen("leave", event)
      : event.pointerType === "mouse"
        ? release()
        : touchCancel(event);
  // A pen moving out of range over the picture.
  const pointerLeave = (event: PointerEvent) => {
    if (penInUse(event)) pen("leave", event);
  };
  // A touch pointer is captured implicitly and "loses" capture on every lift; only a mouse
  // losing capture means the button state is unknown.
  const lostCapture = (event: PointerEvent) => {
    // Releasing capture after a normal mouse-up is expected. Releasing all input
    // there would also release Shift/Ctrl held across clicks and cancel queued touch work.
    if (event.pointerType === "mouse" && heldButtons.size) release();
  };
  // Held touches become a right-click without waiting for the finger to lift.
  const longPress = setInterval(() => {
    if (touchPad && fingers.size) apply(touchPad.pending(performance.now()));
  }, 100);
  const heldTouch = setInterval(() => {
    const contacts = asTouch && display ? realTouch.held() : null;
    if (contacts && display)
      send({ type: "touch", displayId: display.id, contacts });
  }, 50);
  element.addEventListener("pointermove", pointerMove);
  element.addEventListener("pointerdown", pointerDown);
  element.addEventListener("pointerup", pointerUp);
  element.addEventListener("pointercancel", pointerCancel);
  element.addEventListener("pointerleave", pointerLeave);
  element.addEventListener("lostpointercapture", lostCapture);
  element.addEventListener("wheel", wheel, { passive: false });
  element.addEventListener("keydown", key);
  element.addEventListener("keyup", key);
  element.addEventListener("blur", release);
  element.addEventListener("contextmenu", context);
  // A phone's Back, Home and Recents, asked for by the viewer's toolbar.
  const navigate = (event: Event) => {
    const action = (event as CustomEvent<string>).detail;
    if (["back", "home", "recents", "notifications"].includes(action))
      send({ type: "nav", action });
  };
  element.addEventListener("beacon-keyboard", openKeyboard);
  element.addEventListener("beacon-screen-key", screenKey);
  const secureAttention = () => {
    if (!signIn || attention || performance.now() < attentionNext) return;
    release();
    const sequence = send({ type: "secure_attention" });
    if (sequence === undefined) return;
    const timer = setTimeout(() => {
      attention = null;
      signIn.attentionState?.(false);
      onNotice(
        "Ctrl+Alt+Delete could not be confirmed. Check the screen before trying again.",
      );
    }, 6000);
    attention = { sequence, timer };
    signIn.attentionState?.(true);
    onNotice("Requesting Ctrl+Alt+Delete…");
  };
  element.addEventListener("beacon-secure-attention", secureAttention);
  // Privacy mode on the owner's desktop (one connection): blank the computer's own monitor, or show it again.
  const privacy = (event: Event) => {
    if (!signIn) return;
    send({
      type: "local_privacy",
      blank: (event as CustomEvent).detail === true,
    });
  };
  element.addEventListener("beacon-privacy", privacy);
  // Show another of the owner's monitors; the computer answers with the new display.
  const selectMonitor = (event: Event) => {
    const detail = (event as CustomEvent).detail;
    if (!signIn) return;
    // Every monitor at once, only when the computer said it can (an older one ends on a message it does not know).
    if (detail === "all") {
      if (!canShowAll) return;
      release();
      send({ type: "all_monitors" });
      return;
    }
    const index = Number(detail);
    if (!Number.isInteger(index) || index < 0 || index > 15) return;
    release();
    send({ type: "select_monitor", index });
  };
  element.addEventListener("beacon-monitor", selectMonitor);
  // Lock or free the pointer (the button; Esc frees it too, by the browser's own rule).
  const pointerLock = (event: Event) => {
    if (!signIn || !canRelative) return;
    if ((event as CustomEvent).detail === true) {
      const request = element.requestPointerLock as unknown as (options?: {
        unadjustedMovement?: boolean;
      }) => Promise<void> | void;
      Promise.resolve(
        request.call(element, { unadjustedMovement: true }),
      ).catch(() =>
        Promise.resolve(request.call(element)).catch(() => undefined),
      );
    } else if (locked()) document.exitPointerLock();
  };
  element.addEventListener("beacon-pointer-lock", pointerLock);
  // Roadmap M7: ask for the window list, show one window, or go back to the whole screen.
  const appWindow = (event: Event) => {
    const detail = (event as CustomEvent).detail as unknown;
    if (!signIn || !canWindows) return;
    if (detail === "list") send({ type: "list_windows" });
    else if (detail === "screen") {
      release();
      send({ type: "select_monitor", index: monitorIndex });
    } else if (Number.isSafeInteger(detail) && (detail as number) > 0) {
      release();
      send({ type: "select_window", id: detail });
    }
  };
  element.addEventListener("beacon-window", appWindow);
  const stillHere = () => {
    if (signIn) send({ type: "still_here" });
  };
  element.addEventListener("beacon-still-here", stillHere);
  // Roadmap M5: the computer's sound on or off.
  const sound = (event: Event) => {
    unsent.set("sound", (event as CustomEvent).detail === true);
    tellAsked();
  };
  element.addEventListener("beacon-sound", sound);
  // ADR 0080: a terminal on or off, and the picture shown or hidden behind it. Nothing can be sent before the first
  // picture, and a terminal opened with the connection is asked for before that: kept until it has been sent.
  // ADR 0082: the tunnels' channel is asked for the same way.
  const unsent = new Map<
    "terminal" | "picture" | "ports" | "check" | "sound" | "less_data",
    boolean
  >();
  const tellAsked = () => {
    if (!signIn) return;
    for (const [type, on] of unsent)
      if (
        (type === "ports"
          ? canPorts
          : type === "check"
            ? canCheck
            : type === "sound"
              ? canSound
              : type === "less_data"
                ? canLessData
                : canTerminal) &&
        send({ type, on }) !== undefined
      )
        unsent.delete(type);
  };
  const terminal = (event: Event) => {
    unsent.set("terminal", (event as CustomEvent).detail === true);
    tellAsked();
  };
  element.addEventListener("beacon-terminal", terminal);
  const ports = (event: Event) => {
    unsent.set("ports", (event as CustomEvent).detail === true);
    tellAsked();
  };
  element.addEventListener("beacon-ports", ports);
  const check = (event: Event) => {
    unsent.set("check", (event as CustomEvent).detail === true);
    tellAsked();
  };
  element.addEventListener("beacon-check", check);
  const picture = (event: Event) => {
    unsent.set("picture", (event as CustomEvent).detail === true);
    tellAsked();
  };
  element.addEventListener("beacon-picture", picture);
  const lessData = (event: Event) => {
    unsent.set("less_data", (event as CustomEvent).detail === true);
    tellAsked();
  };
  element.addEventListener("beacon-less-data", lessData);
  // ADR 0125: the picture need not be larger than it is shown here. Looked at now and then, because zooming moves the
  // picture without telling anybody, and said once it has stayed the same for a moment.
  let seenSpace = "";
  let toldSpace = "";
  const pictureSpace = () => {
    if (!signIn || !canPictureSpace || document.hidden) return;
    const room = element.getBoundingClientRect();
    const [width, height] = [room.width, room.height].map((side) =>
      Math.min(16_384, Math.round(side * (window.devicePixelRatio || 1))),
    ) as [number, number];
    // Behind the terminal or minimized it has no size at all.
    if (width < 1 || height < 1) return;
    const space = `${width}x${height}`;
    if (space === seenSpace && space !== toldSpace)
      if (send({ type: "picture_space", width, height }) !== undefined)
        toldSpace = space;
    seenSpace = space;
  };
  const watchSpace = setInterval(pictureSpace, 400);
  // Roadmap M6: this device's camera on or off.
  const camera = (event: Event) => {
    if (signIn && canCamera)
      send({ type: "camera", on: (event as CustomEvent).detail === true });
  };
  element.addEventListener("beacon-camera", camera);
  // Roadmap M4: share a folder as a drive, or stop.
  const shareFolder = (event: Event) => {
    if (signIn && canFolder)
      send({
        type: "share_folder",
        on: (event as CustomEvent).detail === true,
      });
  };
  element.addEventListener("beacon-share-folder", shareFolder);
  element.addEventListener("beacon-nav", navigate);
  element.addEventListener("beacon-clipboard-read", requestClipboard);
  element.addEventListener("beacon-clipboard-write", pushClipboardByButton);
  // Session chat with a phone: the viewer's line goes to the phone as a notification it can answer.
  const sendChat = (event: Event) => {
    const text = String((event as CustomEvent).detail ?? "")
      .trim()
      .slice(0, 300);
    if (text && display && !signIn) send({ type: "chat", text });
  };
  element.addEventListener("beacon-chat-send", sendChat);
  // Talking through the phone: the viewer asks the phone to unmute its speaker line, or to mute it again.
  const sendTalk = (event: Event) => {
    if (display && !signIn)
      send({ type: "talk", on: (event as CustomEvent).detail === true });
  };
  element.addEventListener("beacon-talk-send", sendTalk);
  // The phone's PIN screen cannot be captured, so the viewer's own number pad sends one key at a time. Keys go
  // straight to the phone: not kept, not logged, not put in any field.
  const sendLockKey = (event: Event) => {
    const key = String((event as CustomEvent).detail ?? "");
    if (display && !signIn && /^([0-9]|delete|enter)$/.test(key))
      send({ type: "unlock_key", key });
  };
  element.addEventListener("beacon-unlock-key", sendLockKey);
  // The viewer's stand-in for the PIN screen asks the phone to send its layout while it is open.
  const lockScreenView = (event: Event) => {
    if (display && !signIn)
      send({ type: "unlock_view", on: (event as CustomEvent).detail === true });
  };
  element.addEventListener("beacon-unlock-view", lockScreenView);
  // A pattern (cells 0-8, top left to bottom right) or a password, typed by the person at the viewer. Sent straight
  // to the phone: not kept, not logged, not put in any field.
  const sendLockPattern = (event: Event) => {
    const cells = (event as CustomEvent).detail as unknown;
    if (
      display &&
      !signIn &&
      Array.isArray(cells) &&
      cells.length >= 2 &&
      cells.length <= 9 &&
      new Set(cells).size === cells.length &&
      cells.every((cell) => Number.isInteger(cell) && cell >= 0 && cell <= 8)
    )
      send({ type: "unlock_pattern", cells });
  };
  const sendLockPassword = (event: Event) => {
    const text = (event as CustomEvent).detail as unknown;
    if (
      display &&
      !signIn &&
      typeof text === "string" &&
      text.length > 0 &&
      text.length <= 64
    )
      send({ type: "unlock_password", text });
  };
  element.addEventListener("beacon-unlock-pattern", sendLockPattern);
  element.addEventListener("beacon-unlock-password", sendLockPassword);
  window.addEventListener("blur", release);
  document.addEventListener("visibilitychange", visibility);
  const heartbeat = setInterval(() => {
    send({ type: "keep_alive" });
    tellAsked();
    latency.tick((android || (Boolean(signIn) && canPing)) && !document.hidden);
  }, 400);
  return () => {
    release();
    disposed = true;
    latency.close();
    if (attention) clearTimeout(attention.timer);
    clearTimeout(attentionCooldown);
    attention = null;
    signIn?.attentionState?.(false);
    clearInterval(heartbeat);
    clearInterval(longPress);
    clearInterval(heldTouch);
    clearInterval(pasteTimer);
    (
      navigator as Navigator & { keyboard?: { unlock?: () => void } }
    ).keyboard?.unlock?.();
    onState(false);
    channel.onmessage = null;
    channel.onclose = null;
    channel.onerror = null;
    element.removeEventListener("pointermove", pointerMove);
    element.removeEventListener("pointerdown", pointerDown);
    element.removeEventListener("pointerup", pointerUp);
    element.removeEventListener("pointercancel", pointerCancel);
    element.removeEventListener("pointerleave", pointerLeave);
    element.removeEventListener("lostpointercapture", lostCapture);
    element.removeEventListener("wheel", wheel);
    element.removeEventListener("keydown", key);
    element.removeEventListener("keyup", key);
    element.removeEventListener("blur", release);
    element.removeEventListener("contextmenu", context);
    element.removeEventListener("beacon-keyboard", openKeyboard);
    element.removeEventListener("beacon-screen-key", screenKey);
    element.removeEventListener("beacon-secure-attention", secureAttention);
    element.removeEventListener("beacon-privacy", privacy);
    window.removeEventListener("resize", resizeCursor);
    element.removeEventListener("loadeddata", askLocalCursor);
    element.removeEventListener("resize", askLocalCursor);
    element.removeEventListener("loadeddata", askFastFrames);
    element.removeEventListener("resize", askFastFrames);
    if (element.style) element.style.cursor = "";
    element.removeEventListener("beacon-monitor", selectMonitor);
    element.removeEventListener("beacon-pointer-lock", pointerLock);
    element.removeEventListener("beacon-window", appWindow);
    if (settling) clearInterval(settling);
    element.removeEventListener("beacon-still-here", stillHere);
    element.removeEventListener("beacon-sound", sound);
    element.removeEventListener("beacon-camera", camera);
    element.removeEventListener("beacon-terminal", terminal);
    element.removeEventListener("beacon-ports", ports);
    element.removeEventListener("beacon-check", check);
    element.removeEventListener("beacon-picture", picture);
    element.removeEventListener("beacon-less-data", lessData);
    clearInterval(watchSpace);
    if (canLessData)
      element.dispatchEvent(
        new CustomEvent("beacon-less-data-offered", { detail: false }),
      );
    // The next connection says so again, and a terminal that was open is asked for again then.
    if (canTerminal)
      element.dispatchEvent(
        new CustomEvent("beacon-terminal-offered", { detail: false }),
      );
    if (canPorts)
      element.dispatchEvent(
        new CustomEvent("beacon-ports-offered", { detail: false }),
      );
    if (canCheck)
      element.dispatchEvent(
        new CustomEvent("beacon-check-offered", { detail: false }),
      );
    // The next connection may be to a computer that has no camera to offer.
    if (canCamera)
      element.dispatchEvent(
        new CustomEvent("beacon-camera-offered", { detail: false }),
      );
    element.removeEventListener("beacon-share-folder", shareFolder);
    if (locked()) document.exitPointerLock();
    element.removeEventListener("beacon-nav", navigate);
    element.removeEventListener("beacon-clipboard-read", requestClipboard);
    element.removeEventListener(
      "beacon-clipboard-write",
      pushClipboardByButton,
    );
    window.removeEventListener("focus", pushClipboardOnFocus);
    element.removeEventListener("beacon-chat-send", sendChat);
    element.removeEventListener("beacon-talk-send", sendTalk);
    element.removeEventListener("beacon-unlock-key", sendLockKey);
    element.removeEventListener("beacon-unlock-view", lockScreenView);
    element.removeEventListener("beacon-unlock-pattern", sendLockPattern);
    element.removeEventListener("beacon-unlock-password", sendLockPassword);
    if (awaitingClipboard) clearTimeout(awaitingClipboard);
    sink?.remove();
    sink = null;
    waiting.clear();
    announceKeys();
    window.removeEventListener("blur", release);
    document.removeEventListener("visibilitychange", visibility);
  };
}
