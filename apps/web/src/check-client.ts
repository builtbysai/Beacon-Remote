import { size } from "./Health.js";
import { when } from "./when.js";

// The check for what is wrong (ADR 0118), on the `beacon-check-v1` channel: the page says `run`, the computer answers
// with findings, not logs. What each means is written here.
type Raw = Record<string, unknown>;
/** What the computer offers to put right (ADR 0121), and what is asked before it does. */
export type Fix = {
  fix: string;
  name: string;
  label: string;
  question: string;
  warning: string;
};
export type Finding = { title: string; help: string; fixes?: Fix[] };
export type CheckState =
  | "opening"
  | "waiting"
  | "working"
  | "fixing"
  | "closed"
  | { findings: Finding[]; unread: string[] };

const AREAS: Record<string, string> = {
  drives: "drives",
  services: "services",
  crashes: "crashes",
  load: "processor and memory",
  network: "network",
  printer: "printer",
  restart: "restarts",
};
/** "drives, services and network" */
export const areas = (names: string[] = Object.keys(AREAS)) => {
  const known = names.flatMap((name) => AREAS[name] ?? []);
  return known.length > 1
    ? `${known.slice(0, -1).join(", ")} and ${known.at(-1)}`
    : (known[0] ?? "");
};

const text = (value: unknown) =>
  typeof value === "string" ? value.slice(0, 80) : "";
const count = (value: unknown) =>
  typeof value === "number" && Number.isFinite(value) && value > 0
    ? Math.round(value)
    : 0;
const times = (value: unknown) =>
  count(value) === 1 ? "once" : `${count(value)} times`;

const SERVICE: Record<string, string> = {
  printing: "Printing is stopped",
  sound: "Sound is stopped",
  network: "A network service is stopped",
  wifi: "Wi-Fi is stopped",
  shares: "Shared folders are stopped",
};
const PRINTER: Record<string, [string, string]> = {
  paused: ["is paused", "Open its queue in Windows and choose Resume."],
  jam: ["has a paper jam", "Clear it at the printer."],
  paper: ["is out of paper", "Refill it at the printer."],
  ink: ["is out of ink or toner", "Replace it at the printer."],
  offline: [
    "is offline",
    "Check its power and network, then turn it on again.",
  ],
  error: ["reports an error", "Look at the printer itself."],
};
const MB = 1024 ** 2;

/** What a finding means and what helps; null for one this page does not know. */
export function explain(raw: Raw): Finding | null {
  const name = text(raw.name);
  switch (raw.code) {
    case "drive": {
      // The largest first, and only what is worth emptying.
      const places = (
        [
          ["the recycle bin", raw.recycled],
          ["Downloads", raw.downloads],
          ["temporary files", raw.temporary],
        ] as const
      )
        .map(([place, bytes]) => [place, count(bytes)] as const)
        .filter(([, bytes]) => bytes >= 500 * MB)
        .sort(([, one], [, other]) => other - one)
        .map(([place, bytes]) => `${size(bytes)} in ${place}`);
      return {
        title: `Drive ${name} is almost full: ${size(count(raw.free))} free`,
        help: places.length
          ? `There are ${places.join(", ")}.`
          : "Remove programs or files that are no longer needed.",
      };
    }
    case "service":
      return {
        title: SERVICE[text(raw.for)] ?? "A service failed",
        help: `Start “${name}” in Windows Services, or restart the computer.`,
      };
    case "crash":
      return {
        title: `${name} stopped working ${times(raw.times)} this week`,
        help: `${
          Number.isNaN(Date.parse(text(raw.last)))
            ? ""
            : `Last ${when(text(raw.last))}. `
        }Update or reinstall it.`,
      };
    case "stopped":
      return {
        title: `The computer went off without shutting down ${times(raw.times)} this week`,
        help: "Lost power, a held power button or a crash of Windows. If nobody did it, check its power and heat.",
      };
    case "disk":
      return {
        title: "A drive reports errors",
        help: "Back up its files now. The drive may be failing.",
      };
    case "processor":
      return {
        title: `The processor is ${count(raw.percent)}% busy`,
        help: name
          ? `Most of it is ${name}. Closing it helps.`
          : "Several programs share it. Closing some helps.",
      };
    case "memory":
      return {
        title: `Memory is ${count(raw.percent)}% full`,
        help: name
          ? `Most of it is ${name}. Closing it helps.`
          : "Close programs that are not needed.",
      };
    case "router":
      return {
        title: count(raw.lost)
          ? `The way to its router loses ${count(raw.lost)}% of what is sent`
          : `Its router answers slowly: ${count(raw.delay)} ms`,
        help:
          raw.wifi === true
            ? "Weak Wi-Fi. Move it closer to the router, or use a cable."
            : "Try another cable or port, or restart the router.",
      };
    case "names":
      return {
        title: `Name server ${name} does not answer`,
        help: "Websites open slowly or not at all. Set DNS to automatic in its network settings.",
      };
    case "printer": {
      const [what, help] = PRINTER[text(raw.why)] ?? PRINTER.error!;
      return { title: `${name} ${what}`, help };
    }
    case "updates":
      return {
        title: "Updates wait for a restart",
        help: "Restart it when it suits.",
      };
    case "uptime":
      return {
        title: `Not restarted for ${count(raw.days)} days`,
        help: "A restart often helps when it is slow.",
      };
    default:
      return null;
  }
}

/** The fixes of a finding this page knows; the computer names them, the words are here. */
export function fixesOf(raw: Raw): Fix[] {
  const name = text(raw.name);
  const fixes = Array.isArray(raw.fixes) ? (raw.fixes as unknown[]) : [];
  return fixes.flatMap((fix): Fix[] => {
    switch (fix) {
      case "recycle":
        return [
          {
            fix,
            name,
            label: "Empty the recycle bin",
            question: `Empty the recycle bin of drive ${name}?`,
            warning: `${size(count(raw.recycled))} is deleted for good.`,
          },
        ];
      case "temporary":
        return [
          {
            fix,
            name,
            label: "Delete temporary files",
            question: "Delete temporary files?",
            warning:
              "Those not used for a day. Files that are open stay. This cannot be undone.",
          },
        ];
      case "close":
        return [
          {
            fix,
            name,
            label: `Close ${name}`,
            question: `Ask ${name} to close?`,
            warning:
              "All its windows. It may ask there to save first; nothing is forced.",
          },
        ];
      default:
        return [];
    }
  });
}

/** What came of a fix. */
export function fixed(raw: Raw): string {
  if (raw.fix === "close")
    return count(raw.left)
      ? "It is still open. It may be asking to save."
      : "Closed.";
  if (raw.fix === "recycle" || raw.fix === "temporary")
    return count(raw.freed)
      ? `${size(count(raw.freed))} freed.`
      : "Nothing could be deleted.";
  return "That did not work.";
}

export class CheckClient {
  state: (state: CheckState) => void = () => {};
  /** What came of the last fix. */
  result: (text: string) => void = () => {};
  private closed = false;

  constructor(private readonly channel: RTCDataChannel) {
    channel.onmessage = ({ data }) => {
      let body: { type?: unknown; findings?: unknown; unread?: unknown };
      try {
        body = JSON.parse(String(data)) as typeof body;
      } catch {
        return;
      }
      if (
        body.type === "waiting" ||
        body.type === "working" ||
        body.type === "fixing"
      )
        this.state(body.type);
      else if (body.type === "fixed") this.result(fixed(body as Raw));
      else if (body.type === "findings" && Array.isArray(body.findings))
        this.state({
          findings: (body.findings as Raw[]).slice(0, 40).flatMap((raw) => {
            const finding =
              raw && typeof raw === "object" ? explain(raw) : null;
            return finding ? { ...finding, fixes: fixesOf(raw) } : [];
          }),
          unread: Array.isArray(body.unread)
            ? body.unread.filter((area) => typeof area === "string")
            : [],
        });
    };
    channel.onopen = () => this.run();
    channel.onclose = () => {
      if (this.closed) return;
      this.closed = true;
      this.state("closed");
    };
  }
  run() {
    if (this.channel.readyState === "open")
      this.channel.send(JSON.stringify({ type: "run" }));
  }
  fix({ fix, name }: Fix) {
    if (this.channel.readyState === "open")
      this.channel.send(JSON.stringify({ type: "fix", fix, name }));
  }
  close() {
    this.closed = true;
    this.channel.close();
  }
}
