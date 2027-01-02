import type { Look, Machine } from "@beacon-remote/protocol";
import { when } from "./when.js";

/** What the server knows about when a computer was there (ADR 0117). */
export type Timeline = {
  lastHeardAt: string | null;
  /** It normally says when it sleeps or shuts down. */
  signsOff: boolean;
  /** The other computers of its network, if it has any the server can speak for. */
  others: "there" | "silent" | null;
  changes: { state: string; at: string }[];
};

const LABELS: Record<string, string> = {
  online: "Online",
  windows: "Locked or signed out",
  app: "App not connected",
  asleep: "Asleep",
  off: "Off",
  silent: "Lost",
};
export const changeLabel = (state: string) => LABELS[state] ?? "Unknown";

/** A restart is over by then. */
const RESTART_MS = 3 * 60_000;

/** Why a computer is gone, as far as it is known; "" when there is nothing to add. */
export function whyGone(
  machine: Machine,
  timeline: Timeline | null,
  now = Date.now(),
): string {
  if (!timeline || machine.online || machine.revokedAt || machine.phone)
    return "";
  if (!timeline.lastHeardAt) return "";
  const since = `since ${when(timeline.lastHeardAt)}`;
  if (machine.bootState === "asleep")
    return `Asleep ${since}. ${machine.canWake ? "Wake it to connect." : "Press a key on it."}`;
  if (machine.bootState === "off")
    return now - Date.parse(timeline.lastHeardAt) < RESTART_MS
      ? `Off ${since}. After a restart it comes back by itself.`
      : `Off ${since}. Turn it on to connect.`;
  if (machine.bootState) return "";
  if (timeline.others === "there")
    return `Offline ${since}. Its network works, so check the computer itself.`;
  if (timeline.others === "silent")
    return `Offline ${since}, like other computers there. Check the internet or power there.`;
  if (timeline.signsOff)
    return `Offline ${since}. It did not shut down normally: power, network or a crash.`;
  return `Offline ${since}. Why is not known.`;
}

/** What another computer on its network said when asked to look for it (ADR 0128): a finding, never a guess. */
export function lookLine(look: Look): string {
  if (look.answer === "answers")
    return `${look.via} sees it on the network: it has power and is connected. It may be asleep, or its app has stopped.`;
  if (look.answer === "silent")
    return `${look.via} got no answer from it: it is off, unplugged, asleep without answering, or no longer on that network.`;
  if (look.answer === "unknown")
    return `${look.via} has not seen it on that network lately, so it cannot tell.`;
  if (look.late) return `${look.via} did not answer in time.`;
  return `Asking ${look.via} to look…`;
}
