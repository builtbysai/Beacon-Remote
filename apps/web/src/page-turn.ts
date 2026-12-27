import { flushSync } from "react-dom";
import { pageFromHash } from "./Product.js";

/** The order of the pages in the bars: a later one comes in from the right. */
const ORDER = [
  "home",
  "downloads",
  "support",
  "security",
  "signin",
  "computers",
  "sessions",
  "assist",
  "activity",
  "settings",
];
let shown = pageFromHash();

/**
 * Changes the page with a short movement in the direction of the bar. The bars stay where they are. Without it (an older
 * browser, less movement wanted, a connection on the screen, whose picture must not stop) the page simply changes.
 */
export function turnPage(change: () => void, connected: boolean) {
  const next = pageFromHash();
  const from = shown;
  shown = next;
  if (
    from === next ||
    connected ||
    document.hidden ||
    !document.startViewTransition ||
    document.querySelector("dialog[open], .live-view") ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  ) {
    change();
    return;
  }
  const root = document.documentElement;
  root.dataset.turn =
    ORDER.indexOf(next) >= ORDER.indexOf(from) ? "on" : "back";
  const turning = document.startViewTransition(() => flushSync(change));
  // A second change before this one is over takes its place.
  turning.ready.catch(() => undefined);
  void turning.finished.finally(() => {
    if (shown === next) delete root.dataset.turn;
  });
}
