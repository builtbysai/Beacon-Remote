import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { addLayer, dropLayer, layerLeft } from "./back-layers.js";

const still = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/**
 * One highlight that slides to the chosen button of a row, instead of each button having its own. The row gets its
 * place as custom properties and `data-pill`; without them the chosen button is simply highlighted itself (style.css).
 */
export function useSlidingPill(
  row: RefObject<HTMLElement | null>,
  chosen: string,
) {
  useLayoutEffect(() => {
    const element = row.current;
    if (!element) return;
    const place = () => {
      const target = element.querySelector<HTMLElement>(
        ':scope > :is([aria-selected="true"], [aria-pressed="true"], [aria-current="page"])',
      );
      if (!target?.offsetWidth) {
        delete element.dataset.pill;
        return;
      }
      for (const [name, value] of [
        ["x", target.offsetLeft],
        ["y", target.offsetTop],
        ["w", target.offsetWidth],
        ["h", target.offsetHeight],
      ] as const)
        element.style.setProperty(`--pill-${name}`, `${value}px`);
      // It appears in its place; only later moves slide.
      if (!element.dataset.pill) element.dataset.pill = "placed";
      else element.dataset.pill = "slides";
    };
    place();
    const resized = new ResizeObserver(place);
    for (const child of element.children) resized.observe(child);
    return () => resized.disconnect();
  }, [row, chosen]);
}

/** Lets a box grow and shrink smoothly with what is in it (its only child). */
export function useSmoothHeight(box: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const element = box.current;
    const inner = element?.firstElementChild;
    if (!element || !inner) return;
    let height = 0;
    let running: Animation | null = null;
    const resized = new ResizeObserver(() => {
      const next = inner.getBoundingClientRect().height;
      const from = running
        ? element.getBoundingClientRect().height
        : height || next;
      height = next;
      if (Math.abs(from - next) < 2 || still()) return;
      running?.cancel();
      element.style.overflow = "clip";
      const animation = element.animate(
        [{ height: `${from}px` }, { height: `${next}px` }],
        { duration: 260, easing: "cubic-bezier(0.25, 0.8, 0.3, 1)" },
      );
      running = animation;
      animation.onfinish = () => {
        running = null;
        element.style.overflow = "";
      };
    });
    resized.observe(inner);
    return () => {
      resized.disconnect();
      running?.cancel();
    };
  }, [box]);
}

const SHEET = "(max-width: 1100px)";

/**
 * On a phone the computer's details are a sheet over the list: it can be pulled down by its top, tapped away outside, or
 * closed with the phone's Back. Returns the function that closes it with its own movement.
 */
export function useSheet(
  sheet: RefObject<HTMLElement | null>,
  onClose: () => void,
) {
  const done = useRef(onClose);
  done.current = onClose;
  const close = useRef(() => {});
  useEffect(() => {
    const element = sheet.current;
    if (!element) return;
    let closing = false;
    let pulled = 0;
    let start: { x: number; y: number } | null = null;
    const isSheet = () => matchMedia(SHEET).matches;
    close.current = () => {
      if (closing) return;
      closing = true;
      if (!isSheet() || still()) {
        done.current();
        return;
      }
      const leaving = element.animate(
        [
          { transform: `translateY(${pulled}px)` },
          { transform: "translateY(100%)" },
        ],
        { duration: 180, easing: "ease-in", fill: "forwards" },
      );
      leaving.onfinish = leaving.oncancel = () => done.current();
    };

    const down = (event: TouchEvent) => {
      const touch = event.touches[0];
      const top = (event.target as Element).closest(".inspector-top");
      start =
        touch && event.touches.length === 1 && top && isSheet()
          ? { x: touch.clientX, y: touch.clientY }
          : null;
    };
    const move = (event: TouchEvent) => {
      const touch = event.touches[0];
      if (!start || !touch || closing || element.scrollTop > 0) return;
      const distance = touch.clientY - start.y;
      if (!pulled && Math.abs(touch.clientX - start.x) > distance) return;
      pulled = Math.max(0, distance);
      element.style.transform = pulled ? `translateY(${pulled}px)` : "";
      if (pulled && event.cancelable) event.preventDefault();
    };
    const up = () => {
      if (!start) return;
      start = null;
      if (pulled > 90) {
        close.current();
        return;
      }
      if (pulled && !still())
        element.animate(
          [{ transform: `translateY(${pulled}px)` }, { transform: "none" }],
          { duration: 200, easing: "cubic-bezier(0.2, 0.9, 0.3, 1.1)" },
        );
      pulled = 0;
      element.style.transform = "";
    };
    element.addEventListener("touchstart", down, { passive: true });
    element.addEventListener("touchmove", move, { passive: false });
    element.addEventListener("touchend", up);
    element.addEventListener("touchcancel", up);

    // A tap beside the sheet closes it and does nothing else.
    const outside = (event: MouseEvent) => {
      if (!isSheet() || element.contains(event.target as Node)) return;
      event.preventDefault();
      event.stopPropagation();
      close.current();
    };
    document.addEventListener("click", outside, true);

    // Its own step in the history, over whatever lay open before it.
    let layer = isSheet() ? addLayer(window.history, "sheet") : 0;
    const back = () => {
      // A window over the sheet had the step that Back undid: the sheet stays.
      if (!layer || !layerLeft(window.history, layer)) return;
      layer = 0;
      close.current();
    };
    window.addEventListener("popstate", back);
    return () => {
      element.removeEventListener("touchstart", down);
      element.removeEventListener("touchmove", move);
      element.removeEventListener("touchend", up);
      element.removeEventListener("touchcancel", up);
      document.removeEventListener("click", outside, true);
      window.removeEventListener("popstate", back);
      // Closed in another way: the step that Back would have undone goes too. After a link to another page the current
      // step is that page's, and stays.
      if (layer) dropLayer(window.history, layer);
    };
  }, [sheet]);
  return () => close.current();
}

/**
 * The phone's Back while something covers the page: `onBack` instead of leaving the page. A window opened over it has
 * its own step, which goes first.
 */
export function useBackKey(covering: boolean, onBack: () => void) {
  const act = useRef(onBack);
  act.current = onBack;
  useEffect(() => {
    if (!covering) return;
    let layer = 0;
    // Not at once: a window that closed to open this one takes its own step back first.
    const timer = setTimeout(() => {
      layer = addLayer(window.history, "cover");
    }, 400);
    const back = () => {
      // Only our own step: a Back that closed something over us leaves us open.
      if (!layer || !layerLeft(window.history, layer)) return;
      layer = 0;
      act.current();
    };
    window.addEventListener("popstate", back);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("popstate", back);
      if (layer) dropLayer(window.history, layer);
    };
  }, [covering]);
}
