import type { Job } from "./file-queue.js";

const running = ({ status }: Job) =>
  status === "waiting" || status === "active";

/** What to say once a list of files is through: how many, never which, since it can show on a lock screen. */
export function copyDone(before: Job[], after: Job[]): string | null {
  if (!before.some(running) || after.some(running)) return null;
  // Only this round: what had ended before it began was said then.
  const old = new Set(
    before.filter((job) => !running(job)).map(({ id }) => id),
  );
  const count = (status: Job["status"]) =>
    after.filter((job) => job.status === status && !old.has(job.id)).length;
  const done = count("done");
  const failed = count("failed");
  if (!done && !failed) return null;
  const files = (many: number) => `${many} ${many === 1 ? "file" : "files"}`;
  if (!failed) return `${files(done)} copied`;
  return done
    ? `${files(done)} copied, ${failed} failed`
    : `${files(failed)} could not be copied`;
}

export const canAskToTell = () =>
  "Notification" in window && Notification.permission === "default";
export const askToTell = () => Notification.requestPermission();

let title: string | null = null;
/** Says it only to somebody who is not looking at the page: in the tab's title, and as a notification if they allowed it. */
export async function tellCopyDone(text: string) {
  if (!document.hidden) return;
  title ??= document.title;
  document.title = `${text} · Beacon Remote`;
  document.addEventListener(
    "visibilitychange",
    () => {
      if (title !== null) document.title = title;
      title = null;
    },
    { once: true },
  );
  if (!("Notification" in window) || Notification.permission !== "granted")
    return;
  const options = { icon: "/beacon-mark-192.png", tag: "files" };
  // Android allows them only through the service worker.
  const worker = await navigator.serviceWorker?.getRegistration();
  if (worker) await worker.showNotification(text, options);
  else
    new Notification(text, options).onclick = () => {
      window.focus();
    };
}
