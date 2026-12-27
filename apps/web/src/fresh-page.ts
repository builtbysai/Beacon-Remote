/**
 * An installed app is seldom closed: brought back days later it is still the page of that day, talking to newer
 * computers. This looks for a newer page and loads it at a moment when nothing is lost.
 */
const EVERY = 15 * 60_000;
const TRIED = "beacon-remote:newer-page";

/** The files the page starts with; their names change with their contents. */
export const pageFiles = (html: string) =>
  [...html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)]
    .map(([, at]) => at)
    .sort()
    .join(" ");

export type FreshPage = {
  running: string;
  /** The page as the server has it now, or null when it cannot be reached. */
  ask: () => Promise<string | null>;
  /** Whether nothing would be lost now: no connection, no code or form on screen. */
  idle: () => boolean;
  tried: () => string | null;
  reload: (files: string) => void;
};

/** Loads the newer page if there is one and nothing is lost by it. The same version is tried once only. */
export async function refreshPage(page: FreshPage): Promise<boolean> {
  if (!page.running || !page.idle()) return false;
  const html = await page.ask().catch(() => null);
  const files = html ? pageFiles(html) : "";
  if (!files || files === page.running || files === page.tried()) return false;
  // Something may have been started while the server was asked.
  if (!page.idle()) return false;
  page.reload(files);
  return true;
}

/**
 * Looks when the app is brought back, when the network returns, on another page of the site and, while nobody looks at
 * it, now and then. `idle` is told whether the person just went to another page, where nothing is open yet.
 */
export function keepPageFresh(idle: (moved: boolean) => boolean): () => void {
  let asking = false;
  const look = (moved = false) => {
    if (asking) return;
    asking = true;
    void refreshPage({
      running: pageFiles(document.documentElement.outerHTML),
      ask: async () => {
        const answer = await fetch("/", {
          cache: "no-store",
          signal: AbortSignal.timeout(10_000),
        });
        return answer.ok ? answer.text() : null;
      },
      idle: () => idle(moved),
      tried: () => {
        try {
          return sessionStorage.getItem(TRIED);
        } catch {
          return null;
        }
      },
      reload: (files) => {
        try {
          sessionStorage.setItem(TRIED, files);
        } catch {
          return; // Without it a page that stays old would load again and again.
        }
        window.location.reload();
      },
    }).finally(() => {
      asking = false;
    });
  };
  const back = () => {
    if (document.visibilityState === "visible") look();
  };
  const online = () => look();
  const moved = () => look(true);
  document.addEventListener("visibilitychange", back);
  window.addEventListener("online", online);
  window.addEventListener("hashchange", moved);
  const first = setTimeout(look, 5000);
  const timer = setInterval(() => {
    if (document.visibilityState === "hidden") look();
  }, EVERY);
  return () => {
    document.removeEventListener("visibilitychange", back);
    window.removeEventListener("online", online);
    window.removeEventListener("hashchange", moved);
    clearTimeout(first);
    clearInterval(timer);
  };
}
