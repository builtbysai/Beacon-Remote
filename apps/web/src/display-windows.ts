// A window of its own for each of the computer's displays (ADR 0122). There is still one connection, one picture of all
// displays and one driver: a window shows its part of that picture and hands its mouse and keys to the viewer.
import {
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";

export type Box = { x: number; y: number; width: number; height: number };

const around = (boxes: readonly Box[]): Box => {
  const x = Math.min(...boxes.map((box) => box.x));
  const y = Math.min(...boxes.map((box) => box.y));
  return {
    x,
    y,
    width: Math.max(...boxes.map((box) => box.x + box.width)) - x,
    height: Math.max(...boxes.map((box) => box.y + box.height)) - y,
  };
};

/**
 * Where the picture of all displays goes, and how much of each side is cut off, so that only these displays fill a
 * space of this size.
 */
export function partOf(
  screens: readonly Box[],
  shown: readonly number[],
  width: number,
  height: number,
) {
  const all = around(screens);
  const part = around(shown.map((index) => screens[index]!));
  const scale = Math.min(width / part.width, height / part.height);
  const left = (width - part.width * scale) / 2 - (part.x - all.x) * scale;
  const top = (height - part.height * scale) / 2 - (part.y - all.y) * scale;
  const cut = {
    left: (part.x - all.x) * scale,
    top: (part.y - all.y) * scale,
    right: (all.x + all.width - part.x - part.width) * scale,
    bottom: (all.y + all.height - part.y - part.height) * scale,
  };
  return {
    left,
    top,
    width: all.width * scale,
    height: all.height * scale,
    cut,
  };
}

/** Puts the picture there. Its own box stays that of all displays, so a point in it still means the same place. */
function lay(video: HTMLVideoElement, at: ReturnType<typeof partOf>) {
  const { cut } = at;
  const px = (value: number) => `${value}px`;
  Object.assign(video.style, {
    position: "absolute",
    left: px(at.left),
    top: px(at.top),
    width: px(at.width),
    height: px(at.height),
    maxWidth: "none",
    maxHeight: "none",
    objectFit: "contain",
    borderRadius: "0",
    clipPath: `inset(${px(cut.top)} ${px(cut.right)} ${px(cut.bottom)} ${px(cut.left)})`,
  });
}
const LAID = [
  "position",
  "left",
  "top",
  "width",
  "height",
  "max-width",
  "max-height",
  "object-fit",
  "border-radius",
  "clip-path",
];

const open = new Set<Window>();
/** The clipboard of the window the person is in: a browser gives it to no other. */
export const focusedClipboard = (): Clipboard =>
  [...open].find((one) => !one.closed && one.document.hasFocus())?.navigator
    .clipboard ?? navigator.clipboard;

const POINTER = [
  "pointermove",
  "pointerdown",
  "pointerup",
  "pointercancel",
  "pointerleave",
] as const;

/** Hands what happens on the copy to the viewer's own picture, at the same place in it. */
export function passOn(copy: HTMLElement, to: () => HTMLElement | null) {
  const place = (event: MouseEvent) => {
    const from = copy.getBoundingClientRect();
    const target = to()!.getBoundingClientRect();
    return {
      clientX:
        target.left + ((event.clientX - from.left) / from.width) * target.width,
      clientY:
        target.top + ((event.clientY - from.top) / from.height) * target.height,
    };
  };
  const again = (event: Event, made: Event) => {
    if (!to()!.dispatchEvent(made)) event.preventDefault();
  };
  const common = (event: MouseEvent | KeyboardEvent) => ({
    bubbles: true,
    cancelable: true,
    ctrlKey: event.ctrlKey,
    shiftKey: event.shiftKey,
    altKey: event.altKey,
    metaKey: event.metaKey,
  });
  for (const type of POINTER)
    copy.addEventListener(type, (event) => {
      if (!to()) return;
      if (type === "pointerdown") {
        copy.focus();
        copy.setPointerCapture(event.pointerId);
      }
      again(
        event,
        new PointerEvent(type, {
          ...common(event),
          ...place(event),
          pointerId: event.pointerId,
          pointerType: event.pointerType,
          isPrimary: event.isPrimary,
          button: event.button,
          buttons: event.buttons,
          movementX: event.movementX,
          movementY: event.movementY,
          pressure: event.pressure,
          tiltX: event.tiltX,
          tiltY: event.tiltY,
          width: event.width,
          height: event.height,
        }),
      );
    });
  copy.addEventListener(
    "wheel",
    (event) => {
      if (!to()) return;
      again(
        event,
        new WheelEvent("wheel", {
          ...common(event),
          ...place(event),
          deltaX: event.deltaX,
          deltaY: event.deltaY,
          deltaMode: event.deltaMode,
        }),
      );
    },
    { passive: false },
  );
  for (const type of ["keydown", "keyup"] as const)
    copy.addEventListener(type, (event) => {
      if (!to()) return;
      again(
        event,
        new KeyboardEvent(type, {
          ...common(event),
          key: event.key,
          code: event.code,
          location: event.location,
          repeat: event.repeat,
          isComposing: event.isComposing,
        }),
      );
    });
  copy.addEventListener("contextmenu", (event) => event.preventDefault());
  // The wheel and keys go where the viewer's own picture has the focus in its page.
  copy.addEventListener("focus", () => to()?.focus());
  // Out of this window: nothing stays held on the computer.
  copy.addEventListener("blur", () => to()?.dispatchEvent(new Event("blur")));
}

type Shown = { window: Window; video: HTMLVideoElement; bar: HTMLElement };

/** Null when the browser did not allow the window. */
function make(
  name: string,
  screen: Box,
  source: () => HTMLVideoElement | null,
): Shown | null {
  const ratio = screen.width / screen.height;
  const height = Math.round(
    Math.min(window.screen.availHeight * 0.7, screen.height),
  );
  const made = window.open(
    "",
    "",
    `popup,width=${Math.round(height * ratio)},height=${height + 40}`,
  );
  if (!made) return null;
  const page = made.document;
  page.title = name;
  page.documentElement.lang = document.documentElement.lang;
  for (const sheet of document.querySelectorAll(
    'link[rel="stylesheet"], style',
  )) {
    const copied = page.importNode(sheet, true);
    // This window's own address is about:blank.
    if (sheet instanceof HTMLLinkElement)
      (copied as HTMLLinkElement).href = sheet.href;
    page.head.append(copied);
  }
  page.body.className = "display-window";
  const bar = page.createElement("header");
  const title = page.createElement("span");
  title.textContent = name;
  const full = page.createElement("button");
  full.type = "button";
  full.textContent = "Full screen";
  full.onclick = () => void page.documentElement.requestFullscreen();
  bar.append(title, full);
  const area = page.createElement("main");
  const video = page.createElement("video");
  video.autoplay = true;
  video.muted = true;
  video.playsInline = true;
  video.tabIndex = 0;
  video.setAttribute("aria-label", name);
  area.append(video);
  page.body.append(bar, area);
  passOn(video, source);
  video.focus();
  open.add(made);
  return { window: made, video, bar };
}

export type DisplayWindows = {
  /** Displays that have a window of their own. */
  apart: number[];
  open: (index: number) => boolean;
  /** Brings every display back into the viewer. */
  close: () => void;
};

export function useDisplayWindows(
  video: RefObject<HTMLVideoElement | null>,
  computer: string,
  monitors: { all: boolean; screens?: readonly Box[] },
  /** The connection ended for good, or shows something else. */
  over: boolean,
): DisplayWindows {
  const [apart, setApart] = useState<number[]>([]);
  const windows = useRef(new Map<number, Shown>());
  const close = useCallback(() => {
    for (const { window: made } of windows.current.values()) {
      open.delete(made);
      made.close();
    }
    windows.current.clear();
    setApart([]);
  }, []);
  useEffect(() => {
    if (over) close();
  }, [over, close]);
  useEffect(() => {
    // They would stay as empty windows: closed with this page.
    window.addEventListener("pagehide", close);
    return () => {
      window.removeEventListener("pagehide", close);
      close();
    };
  }, [close]);

  const screens = monitors.screens;
  const together = monitors.all;
  useEffect(() => {
    const picture = video.current;
    const area = picture?.parentElement;
    if (!apart.length || !picture || !area) return;
    // Gone displays (a monitor was unplugged) take their windows with them.
    if (together && screens && apart.some((index) => !screens[index])) {
      close();
      return;
    }
    const lead = () => {
      const ready = together && screens !== undefined;
      for (const [index, shown] of windows.current) {
        if (shown.video.srcObject !== picture.srcObject)
          shown.video.srcObject = picture.srcObject;
        // Between two connections, or while one display is shown: not somebody else's part.
        shown.video.style.visibility = ready ? "" : "hidden";
        const space = shown.video.parentElement!;
        if (ready)
          lay(
            shown.video,
            partOf(screens, [index], space.clientWidth, space.clientHeight),
          );
        shown.video.style.cursor = picture.style.cursor;
      }
      if (!ready) return;
      const rest = screens
        .map((_, index) => index)
        .filter((index) => !windows.current.has(index));
      lay(
        picture,
        partOf(
          screens,
          rest.length ? rest : screens.map((_, index) => index),
          area.clientWidth,
          area.clientHeight,
        ),
      );
    };
    lead();
    const sizes = new ResizeObserver(lead);
    sizes.observe(area);
    for (const type of ["loadeddata", "resize", "playing"])
      picture.addEventListener(type, lead);
    const ears = [...windows.current].map(([index, { window: made }]) => {
      const gone = () => {
        // Its page is left when it is closed, by its own button too.
        open.delete(made);
        windows.current.delete(index);
        setApart([...windows.current.keys()]);
      };
      const focus = () => window.dispatchEvent(new Event("focus"));
      made.addEventListener("resize", lead);
      made.addEventListener("pagehide", gone);
      made.addEventListener("focus", focus);
      return () => {
        made.removeEventListener("resize", lead);
        made.removeEventListener("pagehide", gone);
        made.removeEventListener("focus", focus);
      };
    });
    return () => {
      sizes.disconnect();
      for (const type of ["loadeddata", "resize", "playing"])
        picture.removeEventListener(type, lead);
      for (const quiet of ears) quiet();
      for (const name of LAID) picture.style.removeProperty(name);
    };
  }, [apart, screens, together, video, close]);

  return {
    apart,
    open(index) {
      const known = windows.current.get(index);
      if (known) {
        known.window.focus();
        return true;
      }
      if (!screens?.[index]) return false;
      const made = make(
        `${computer} · Display ${index + 1}`,
        screens[index],
        () => video.current,
      );
      if (!made) return false;
      windows.current.set(index, made);
      setApart([...windows.current.keys()]);
      return true;
    },
    close,
  };
}
