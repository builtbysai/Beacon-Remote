// Copies straight from one computer to another (ADR 0119). The page gives each computer its half of the order over that
// computer's own connection. Until the other computer is opened, its half waits in this browser. A computer's key comes
// from the computer itself, never from the server.
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api.js";
import {
  type DeviceCopy,
  type DriveClient,
  type DriveReply,
  DriveRefused,
} from "./drive-client.js";

const COMPUTERS = "beacon-remote:copy-computers";
const HALVES = "beacon-remote:copy-halves";
/** As long as a computer keeps an order. */
const LASTS_MS = 24 * 60 * 60 * 1000;
const EVERY_MS = 2000;

export type CopyComputer = { id: string; key: string; name: string };
/** What the receiving computer still has to be told. */
type Half = {
  link: string;
  to: string;
  from: string;
  fromKey: string;
  until: number;
  /** Its folder is chosen there, by hand: until then it is not handed over. */
  choose?: string;
};
type Copies = Extract<DriveReply, { type: "copies" }>;

const texts = (one: unknown, names: string[]) =>
  typeof one === "object" &&
  one !== null &&
  names.every(
    (name) => typeof (one as Record<string, unknown>)[name] === "string",
  );
const isComputer = (one: unknown): one is CopyComputer =>
  texts(one, ["id", "key", "name"]);
const isHalf = (one: unknown): one is Half =>
  texts(one, ["link", "to", "from", "fromKey"]) &&
  typeof (one as Half).until === "number";

function read<T>(key: string, valid: (one: unknown) => one is T): T[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(kept) ? kept.filter(valid) : [];
  } catch {
    return [];
  }
}
/** False when this browser keeps nothing: then no order may be begun, as its other half would be lost. */
function write(key: string, list: unknown[]): boolean {
  try {
    localStorage.setItem(key, JSON.stringify(list));
    return true;
  } catch {
    return false;
  }
}

export const copyComputers = () => read(COMPUTERS, isComputer);
export const waitingHalves = (now = Date.now()) =>
  read(HALVES, isHalf).filter((half) => half.until > now);
const dropHalf = (link: string) =>
  write(
    HALVES,
    waitingHalves().filter((half) => half.link !== link),
  );

/** Remembers what a computer said of itself, or forgets it when copies are off there. */
export function learn(said: Copies, name: string): void {
  const others = copyComputers().filter((one) => one.id !== said.machine);
  write(
    COMPUTERS,
    said.on ? [...others, { id: said.machine, key: said.key, name }] : others,
  );
}

async function ask(
  client: DriveClient,
  command: Parameters<DriveClient["run"]>[0],
): Promise<Copies> {
  const reply = await client.run(command);
  if (reply.type !== "copies") throw new Error("Unexpected reply to copies.");
  return reply;
}

/** Tells this computer the halves that wait for it. One it refuses for good is dropped, and said. */
export async function deliver(
  client: DriveClient,
  said: Copies,
): Promise<Copies> {
  let last = said;
  if (!said.on) return last;
  for (const half of waitingHalves().filter(
    (one) => one.to === said.machine && one.choose === undefined,
  )) {
    if (!said.copies.some((copy) => copy.link === half.link))
      try {
        last = await ask(client, {
          op: "copy",
          link: half.link,
          sends: false,
          other: half.from,
          otherKey: half.fromKey,
        });
      } catch (failure) {
        // Full, or files not allowed yet: maybe later. A lost connection: again on the next one.
        if (
          failure instanceof DriveRefused &&
          !["copies-full", "files-first", "no-answer"].includes(failure.reason)
        )
          dropHalf(half.link);
        throw failure;
      }
    dropHalf(half.link);
  }
  return last;
}

/** Those that wait for a folder on this computer. */
export const toPlace = (machine: string) =>
  waitingHalves().filter(
    (half) => half.to === machine && half.choose !== undefined,
  );

/** Lets them arrive in this folder of the shared one, or where every sent file goes. A refusal leaves them waiting. */
export async function place(
  client: DriveClient,
  said: Copies,
  path?: string[],
): Promise<Copies> {
  let last = said;
  for (const half of toPlace(said.machine)) {
    last = await ask(client, {
      op: "copy",
      link: half.link,
      sends: false,
      other: half.from,
      otherKey: half.fromKey,
      ...(path ? { path } : {}),
    });
    dropHalf(half.link);
  }
  return last;
}

/**
 * Orders one copy: this computer gets its half now, the other one's waits in this browser. With no path, the device is a
 * phone and the person there picks the file.
 */
export async function order(
  client: DriveClient,
  here: Copies,
  to: CopyComputer,
  path: string[] | null,
  choose = false,
): Promise<Copies> {
  const link = crypto.randomUUID();
  // The other half first: were it lost, this computer would wait a day for nobody.
  const half: Half = {
    link,
    to: to.id,
    from: here.machine,
    fromKey: here.key,
    until: Date.now() + LASTS_MS,
    ...(choose && path ? { choose: path[path.length - 1] ?? "" } : {}),
  };
  if (!write(HALVES, [...waitingHalves(), half]))
    throw new Error("This browser cannot keep the order.");
  try {
    return await ask(client, {
      op: "copy",
      link,
      sends: true,
      other: to.id,
      otherKey: to.key,
      ...(path ? { path } : { pick: true as const }),
    });
  } catch (failure) {
    dropHalf(link);
    throw failure;
  }
}

const ENDED: Record<string, string> = {
  stopped: "Stopped",
  late: "Not finished within a day",
  off: "Copies were turned off",
  changed: "It changed meanwhile",
  source: "Something in it could not be read",
  many: "Too many files in one folder",
  full: "Not enough room",
  disk: "Could not be saved",
  name: "The name is not allowed there",
  size: "A file is over 2 GB",
  damaged: "Did not arrive intact",
  stranger: "Another computer answered",
  removed: "A computer was removed",
};

/** What the list says about one copy. */
export function copyLine(
  copy: DeviceCopy,
  computers: readonly Pick<CopyComputer, "id" | "name">[],
  halves: readonly Pick<Half, "link" | "choose">[],
): string {
  const other =
    computers.find((one) => one.id === copy.other)?.name ??
    "the other computer";
  if (copy.state === "done")
    return copy.sends ? `Copied to ${other}` : `Copied from ${other}`;
  if (copy.state === "copying")
    return `${copy.size ? Math.floor((copy.sent / copy.size) * 100) : 0}% ${copy.sends ? "to" : "from"} ${other}${copy.relayed ? " over the relay" : ""}`;
  if (copy.state === "choose")
    return `Choose the file on the phone for ${other}`;
  if (copy.state === "waiting") {
    const half = halves.find((one) => one.link === copy.link);
    if (!half) return `Waiting for ${other}`;
    return half.choose === undefined
      ? `Open ${other} once to start`
      : `Open Files on ${other} and choose a folder`;
  }
  return ENDED[copy.state] ?? "Stopped";
}

/** The copies of the computer this view is connected to. `null` while it has not said anything about them. */
export function useDeviceCopies(
  drive: () => DriveClient | null,
  ready: boolean,
  name: string,
  /** Somebody is looking at the list. */
  watched: boolean,
) {
  const [said, setSaid] = useState<Copies | null>(null);
  const [error, setError] = useState("");
  const client = useRef(drive);
  client.current = drive;
  const busy = useRef(false);
  const look = useCallback(async () => {
    const current = client.current();
    if (!current?.connected || busy.current) return;
    busy.current = true;
    try {
      const reply = await ask(current, { op: "copies" });
      learn(reply, name);
      setSaid(reply);
      setSaid(await deliver(current, reply));
      setError("");
    } catch (failure) {
      // Somebody who may not order copies is not told about them.
      if (
        !(failure instanceof DriveRefused) ||
        ["not-permitted", "invalid", "no-answer"].includes(failure.reason)
      )
        return;
      setError(failure.message);
    } finally {
      busy.current = false;
    }
  }, [name]);
  useEffect(() => {
    if (!ready) return;
    void look();
    // Another view of this browser ordered a copy to this computer.
    const heard = (event: StorageEvent) => {
      if (event.key === HALVES) void look();
    };
    window.addEventListener("storage", heard);
    const timer = watched ? setInterval(() => void look(), EVERY_MS) : null;
    return () => {
      window.removeEventListener("storage", heard);
      if (timer) clearInterval(timer);
    };
  }, [ready, watched, look]);
  // A copy ordered in another browser: this one does not know the other computer yet, but the account does.
  const [names, setNames] = useState<{ id: string; name: string }[]>([]);
  const unknown = Boolean(
    said?.copies.some(
      (copy) => !copyComputers().some((one) => one.id === copy.other),
    ),
  );
  useEffect(() => {
    if (!unknown || !watched) return;
    let current = true;
    api<{ machines: { id: string; name: string }[] }>("machines")
      .then(({ machines }) => {
        if (current) setNames(machines);
      })
      .catch(() => {});
    return () => {
      current = false;
    };
  }, [unknown, watched]);
  return {
    said: ready ? said : null,
    names,
    error,
    async copy(to: CopyComputer, paths: string[][], choose: boolean) {
      const current = client.current();
      if (!current || !said) return;
      for (const path of paths)
        setSaid(await order(current, said, to, path, choose));
    },
    /** A phone: the person there picks one file, which goes straight to that device. */
    async pick(to: CopyComputer) {
      const current = client.current();
      if (current && said) setSaid(await order(current, said, to, null));
    },
    async place(path?: string[]) {
      const current = client.current();
      if (current && said) setSaid(await place(current, said, path));
    },
    async stop(link: string) {
      dropHalf(link);
      const current = client.current();
      if (current) setSaid(await ask(current, { op: "copy-stop", link }));
    },
  };
}
export type DeviceCopies = ReturnType<typeof useDeviceCopies>;
