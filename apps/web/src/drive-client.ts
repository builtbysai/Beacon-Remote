// The viewer's side of the `beacon-drive-v1` channel (P1-4). Commands go out one at a time as JSON; each reply
// answers the oldest outstanding command. A refusal or a dead channel rejects the request, so the UI can say why.

export type DriveEntry = { name: string; isDir: boolean; size: number };

export type DriveCommand =
  | { op: "list"; path: string[]; from?: number }
  | { op: "stat"; path: string[] }
  | { op: "read"; path: string[]; offset: number; length: number }
  | { op: "write"; path: string[]; offset: number; data: string }
  | { op: "mkdir"; path: string[] }
  | { op: "rename"; from: string[]; to: string[] }
  | { op: "delete"; path: string[] }
  | { op: "copies" }
  | {
      op: "copy";
      link: string;
      sends: boolean;
      other: string;
      otherKey: string;
      path?: string[];
      /** A phone: the person there picks the file (ADR 0119). */
      pick?: true;
    }
  | { op: "copy-stop"; link: string };

/** A copy straight to or from another computer (ADR 0119), as this computer tells it. */
export type DeviceCopy = {
  link: string;
  sends: boolean;
  other: string;
  /** "waiting", "choose" (a phone waits for the file to be picked there), "copying", "done", or why it ended. */
  state: string;
  name: string;
  sent: number;
  size: number;
  /** It goes over the relay: the two computers cannot reach each other. */
  relayed?: boolean;
};

export type DriveReply =
  | { type: "entries"; entries: DriveEntry[]; write?: boolean; next?: number }
  | { type: "stat"; entry: DriveEntry }
  | { type: "data"; data: string }
  | {
      type: "copies";
      on: boolean;
      machine: string;
      key: string;
      copies: DeviceCopy[];
      /** A phone that sends a file picked on it. */
      picks?: boolean;
    }
  | { type: "done" };

const refusalText: Record<string, string> = {
  "not-permitted": "Ask for Shared folder access first, then browse again.",
  "no-folder": "The computer has no shared folder set up.",
  "read-only": "The shared folder is read-only for this connection.",
  expired: "Shared folder access has expired. Ask again.",
  "unsafe-path": "That name is not allowed in the shared folder.",
  "files-first": "Allow files there to receive the copy.",
  "copies-off": "Turn on “Copies between my devices” in that computer’s app.",
  "copies-full": "That computer has 32 copies waiting already.",
  source: "That file cannot be read.",
  "too-large": "That transfer is larger than one step allows.",
  "reparse-point":
    "The computer will not follow links out of the shared folder.",
};

export class DriveRefused extends Error {
  constructor(readonly reason: string) {
    super(
      refusalText[reason] ?? `The computer refused the request (${reason}).`,
    );
  }
}

type Pending = {
  resolve: (reply: DriveReply) => void;
  reject: (error: Error) => void;
};

/** A channel-shaped sender, so the client can be tested without a real peer connection. */
export type DriveTransport = {
  send(text: string): void;
  readonly open: boolean;
};

export class DriveClient {
  private queue: Pending[] = [];
  private closed = false;
  /** Whether the computer said this folder may be changed; known after the first list. */
  mayChange = false;

  constructor(private readonly transport: DriveTransport) {}

  get connected(): boolean {
    return !this.closed && this.transport.open;
  }

  /** Called for every text message the computer sends on the drive channel. */
  receive(text: string): void {
    const pending = this.queue.shift();
    if (!pending) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      pending.reject(new Error("The computer sent an unreadable reply."));
      return;
    }
    const reply = parsed as { type?: string; reason?: string };
    if (reply.type === "refused") {
      pending.reject(new DriveRefused(reply.reason ?? "unknown"));
    } else if (
      reply.type === "entries" ||
      reply.type === "stat" ||
      reply.type === "data" ||
      reply.type === "copies" ||
      reply.type === "done"
    ) {
      pending.resolve(parsed as DriveReply);
    } else {
      pending.reject(new Error("The computer sent an unknown reply."));
    }
  }

  /** The channel ended: everything waiting is rejected at once. */
  close(): void {
    this.closed = true;
    for (const pending of this.queue.splice(0)) {
      pending.reject(new Error("The shared folder connection ended."));
    }
  }

  run(command: DriveCommand): Promise<DriveReply> {
    if (this.closed || !this.transport.open) {
      return Promise.reject(new Error("The shared folder is not connected."));
    }
    return new Promise<DriveReply>((resolve, reject) => {
      this.queue.push({ resolve, reject });
      this.transport.send(JSON.stringify(command));
    });
  }

  /** Everything in a folder. A long list comes in parts. */
  async list(path: string[]): Promise<DriveEntry[]> {
    const all: DriveEntry[] = [];
    for (let from: number | undefined; ;) {
      const reply = await this.run({
        op: "list",
        path,
        ...(from ? { from } : {}),
      });
      if (reply.type !== "entries")
        throw new Error("Unexpected reply to list.");
      this.mayChange = reply.write === true;
      all.push(...reply.entries);
      // Each part must move on, or a wrong answer would ask for ever.
      if (!reply.next || reply.next <= (from ?? 0)) return all;
      from = reply.next;
    }
  }
}

/** What one read asks for: the most the computer puts in one answer. */
export const DRIVE_CHUNK = 45 * 1024;

function base64ToBytes(text: string): Uint8Array {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/** One piece of a file, exactly as long as asked for; a shorter one means the file changed. */
export async function readBlock(
  client: DriveClient,
  path: string[],
  offset: number,
  length: number,
): Promise<Uint8Array> {
  const reply = await client.run({ op: "read", path, offset, length });
  if (reply.type !== "data") throw new Error("Unexpected reply to read.");
  const bytes = base64ToBytes(reply.data);
  if (bytes.length !== length)
    throw new Error("The file changed while it was read.");
  return bytes;
}

export const driveOps = {
  mkdir: (client: DriveClient, path: string[]) =>
    client.run({ op: "mkdir", path }),
  rename: (client: DriveClient, from: string[], to: string[]) =>
    client.run({ op: "rename", from, to }),
  remove: (client: DriveClient, path: string[]) =>
    client.run({ op: "delete", path }),
  stat: (client: DriveClient, path: string[]) =>
    client.run({ op: "stat", path }),
};
