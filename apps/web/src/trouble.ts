import type { Machine } from "@beacon-remote/protocol";
import { hostReturning } from "./computer-status.js";
import type { PeerNumbers } from "./peer-numbers.js";

/**
 * The troubleshooting helper: fixed rules that turn what is measured anyway into one line saying what to do
 * (docs/research/p2-options.md). Nothing is sent anywhere, and nothing is said that was not measured.
 */

/** Why a device cannot be reached now; "" when nothing here speaks against it. */
export function whyAway(machine: Machine, now = Date.now()): string {
  if (machine.revokedAt) return "Removed. Add it again to connect.";
  if (machine.online) return "";
  switch (machine.bootState) {
    case "signed-out":
      return "Sign in to Windows to use the desktop.";
    case "locked":
      return "Locked. The desktop is available after unlock.";
    case "starting":
      return hostReturning(machine.lastSeenAt, now)
        ? "Reconnecting…"
        : "Open Beacon Remote on it and choose Go online.";
    case "asleep":
      return machine.canWake
        ? "Asleep. Wake it to connect."
        : "Asleep. Press a key on it.";
    case "off":
      return "Shut down. Turn it on to connect.";
    default:
      return machine.phone
        ? "Offline. Open Beacon Remote on the phone."
        : "Offline. Check its power and network.";
  }
}

/** The same after a connection failed or was lost: then a device that is online needs an explanation too. */
export function whyLost(
  machine: Machine | undefined,
  internet: boolean,
  worked: boolean,
): string {
  if (!internet) return "This device has no internet.";
  if (!machine) return "";
  // Windows is there and can be connected to; the desktop's own app has nothing to do with that.
  if (machine.bootState === "locked" || machine.bootState === "signed-out")
    return "";
  const away = whyAway(machine);
  if (away) return away;
  if (machine.homeOnly) return "It only answers inside its own network.";
  // It got through before, so nothing in between forbids it.
  if (worked) return "It is online, but the line to it does not hold.";
  return "It is online. A firewall or VPN may be in the way.";
}

export type LineSample = Pick<PeerNumbers, "route" | "roundTripMs"> & {
  lossPct: number | null;
  decodeMs: number | null;
  bitrateMbps: number | null;
};
export type LineTrouble = {
  kind: "loss" | "delay" | "slow-here" | "drops";
  text: string;
  lessDataHelps: boolean;
};

/** Samples looked at together, so that one bad second says nothing. */
export const LINE_SAMPLES = 5;
const DROPS = 3;
const DROPS_WITHIN_MS = 10 * 60_000;

const middle = (values: (number | null)[]) => {
  const known = values
    .filter((value): value is number => value !== null)
    .sort((one, other) => one - other);
  // Mostly unknown is unknown.
  return known.length * 2 > LINE_SAMPLES
    ? known[Math.floor(known.length / 2)]!
    : null;
};

/** What is wrong with a running connection, the most useful first; null when it is fine or not yet known. */
export function lineTrouble(
  samples: LineSample[],
  drops: { count: number; lastAt: number | null },
  now = Date.now(),
): LineTrouble | null {
  const last = samples.slice(-LINE_SAMPLES);
  if (last.length === LINE_SAMPLES) {
    // "Use less data" holds the picture to 1 Mbit/s (ADR 0110): no help where less than that gets through.
    const lessDataHelps =
      (middle(last.map((sample) => sample.bitrateMbps)) ?? 0) > 1.2;
    const loss = middle(last.map((sample) => sample.lossPct));
    if (loss !== null && loss >= 3)
      return {
        kind: "loss",
        text: `The line loses ${Math.round(loss)}% of what is sent. A cable or stronger Wi-Fi helps.`,
        lessDataHelps,
      };
    const delay = middle(last.map((sample) => sample.roundTripMs));
    if (delay !== null && delay > 300)
      return last.at(-1)!.route === "Relayed"
        ? {
            kind: "delay",
            text: "Slow, and through the relay. Another network may connect directly.",
            lessDataHelps,
          }
        : {
            kind: "delay",
            text: "Slow line. Stop downloads, or try another network.",
            lessDataHelps,
          };
    // Longer than a picture lasts at 30 a second: they pile up here, whatever the line does.
    const decode = middle(last.map((sample) => sample.decodeMs));
    if (decode !== null && decode > 33)
      return {
        kind: "slow-here",
        text: "This device is slow to show the picture. Close other apps and tabs.",
        lessDataHelps: false,
      };
  }
  if (
    drops.count >= DROPS &&
    drops.lastAt !== null &&
    now - drops.lastAt < DROPS_WITHIN_MS
  )
    return {
      kind: "drops",
      text: `Dropped ${drops.count} times. Check the Wi-Fi on both sides.`,
      lessDataHelps: false,
    };
  return null;
}
