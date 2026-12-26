import { useSyncExternalStore } from "react";

/** The browser's own offer to install the site as an app (Chrome, Edge, Android). */
type InstallEvent = Event & {
  prompt: () => Promise<void>;
  userChoice: Promise<{ outcome: string }>;
};
let offer: InstallEvent | null = null;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((listener) => listener());

export function startApp() {
  window.addEventListener("beforeinstallprompt", (event) => {
    event.preventDefault();
    offer = event as InstallEvent;
    tell();
  });
  window.addEventListener("appinstalled", () => {
    offer = null;
    tell();
  });
  // Not in development, where it would keep old files.
  if (import.meta.env.PROD && "serviceWorker" in navigator)
    window.addEventListener("load", () => {
      void navigator.serviceWorker.register("/sw.js").catch(() => {});
    });
}

const installed = () =>
  matchMedia("(display-mode: standalone)").matches ||
  (navigator as { standalone?: boolean }).standalone === true;
/** iPhones and iPads install from the Share menu and offer nothing to the page. */
const apple = () =>
  /iPhone|iPad/.test(navigator.userAgent) ||
  (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);

export type InstallWay = "ask" | "share-menu" | null;
export function useInstall(): [InstallWay, () => Promise<void>] {
  const way = useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    (): InstallWay =>
      installed() ? null : offer ? "ask" : apple() ? "share-menu" : null,
  );
  return [
    way,
    async () => {
      const asked = offer;
      offer = null;
      await asked?.prompt();
      tell();
    },
  ];
}

const watchNetwork = (listener: () => void) => {
  window.addEventListener("online", listener);
  window.addEventListener("offline", listener);
  return () => {
    window.removeEventListener("online", listener);
    window.removeEventListener("offline", listener);
  };
};
/** Whether this device says that it has a network at all. */
export const useOnline = () =>
  useSyncExternalStore(watchNetwork, () => navigator.onLine);
