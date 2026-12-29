import type { Machine } from "@beacon-remote/protocol";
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

/** Why a computer that said nothing is gone, as far as it is known; "" when there is nothing to add. */
export function whyGone(machine: Machine, timeline: Timeline | null): string {
  if (!timeline || machine.online || machine.revokedAt || machine.phone)
    return "";
  if (!timeline.lastHeardAt) return "";
  const since = `since ${when(timeline.lastHeardAt)}`;
  if (machine.bootState === "asleep") return `Asleep ${since}.`;
  if (machine.bootState === "off") return `Off ${since}.`;
  if (machine.bootState) return "";
  if (timeline.others === "there")
    return `Offline ${since}. Its network works, so check the computer itself.`;
  if (timeline.others === "silent")
    return `Offline ${since}, like other computers there. Check the internet or power there.`;
  if (timeline.signsOff)
    return `Offline ${since}. It did not shut down normally: power, network or a crash.`;
  return `Offline ${since}. Why is not known.`;
}
