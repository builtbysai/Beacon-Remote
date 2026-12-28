// Saving to the person's own Google Drive (ADR 0099). The bytes go from this browser straight to Google in pieces; a
// piece that does not arrive is sent again from where Google says it stopped. Nothing is visible in Drive until the last
// piece, and nothing there is ever read, replaced or deleted.
import { api, ApiError } from "./api.js";
import type { Copy } from "./file-queue.js";

export type DriveState = {
  available: boolean;
  connected: boolean;
  waiting: boolean;
};
export type DriveSink = {
  write(bytes: Uint8Array): Promise<void>;
  finish(): Promise<void>;
  discard(): Promise<void>;
};

/** Google wants whole multiples of 256 KiB. */
const PIECE = 8 * 1024 * 1024;
/** Tries without any progress before giving up, about a minute in all. */
const MAX_TRIES = 7;
const FOLDER = "application/vnd.google-apps.folder";
const TOP = "Beacon Remote";
const FILES = "https://www.googleapis.com/drive/v3/files";
const UPLOAD = "https://www.googleapis.com/upload/drive/v3/files";

const pause = (ms: number, signal?: AbortSignal) =>
  new Promise<void>((resolve, reject) => {
    const stop = () => {
      clearTimeout(timer);
      reject(new DOMException("Stopped", "AbortError"));
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", stop);
      resolve();
    }, ms);
    if (signal?.aborted) stop();
    else signal?.addEventListener("abort", stop, { once: true });
  });

/** Why Google refused, or null if it is worth another try. */
async function refusal(response: Response): Promise<string | null> {
  if (response.status === 429 || response.status >= 500) return null;
  const said = (await response.json().catch(() => null)) as {
    error?: { errors?: { reason?: string }[] };
  } | null;
  const reason = said?.error?.errors?.[0]?.reason ?? "";
  if (/rateLimitExceeded/i.test(reason)) return null;
  if (reason === "storageQuotaExceeded") return "Your Google Drive is full.";
  if (response.status === 404 || response.status === 410)
    return "Google dropped this upload. Try again.";
  return "Google Drive refused this file.";
}

export class GoogleDrive {
  private token = "";
  private until = 0;
  private folders = new Map<string, Promise<string>>();

  constructor(
    private readonly ask: typeof api = api,
    private readonly send: typeof fetch = (...all) => fetch(...all),
    private readonly wait: typeof pause = pause,
  ) {}

  state(): Promise<DriveState> {
    return this.ask<DriveState>("drive");
  }

  /** Opens Google's page in its own window and waits for the answer. Called while a click still counts as one. */
  async connect(signal: AbortSignal): Promise<void> {
    this.forget();
    const page = window.open("", "_blank", "popup,width=520,height=680");
    if (!page)
      throw new Error("Allow the Google window to open, then try again.");
    try {
      page.opener = null;
      page.location.href = (
        await this.ask<{ url: string }>("drive/connect", {}, signal)
      ).url;
      for (;;) {
        await this.wait(2000, signal);
        const state = await this.state();
        if (state.waiting) continue;
        if (!state.connected)
          throw new Error("Google Drive was not connected.");
        return;
      }
    } finally {
      page.close();
    }
  }

  async disconnect(): Promise<void> {
    this.forget();
    await this.ask("drive/disconnect", {});
  }

  private forget() {
    this.token = "";
    this.folders.clear();
  }

  /** A request to Google in this person's name; tried again while Google is busy or out of reach. */
  private async request(
    url: string,
    init: RequestInit,
    signal?: AbortSignal,
  ): Promise<Response> {
    let renewed = false;
    for (let tries = 1; ; tries++) {
      let response: Response | null = null;
      try {
        response = await this.once(url, init, signal);
      } catch (error) {
        if (signal?.aborted || !(error instanceof TypeError)) throw error;
      }
      if (response?.ok) return response;
      if (response?.status === 401 && !renewed) {
        renewed = true;
        this.token = "";
        continue;
      }
      const why = response && (await refusal(response));
      if (why) throw new Error(why);
      if (tries >= MAX_TRIES) throw new Error("Google Drive did not answer.");
      await this.wait(backOff(tries), signal);
    }
  }

  private async once(url: string, init: RequestInit, signal?: AbortSignal) {
    if (!this.token || Date.now() >= this.until) {
      try {
        const given = await this.ask<{
          token: string;
          expiresInSeconds: number;
        }>("drive/token", {}, signal);
        this.token = given.token;
        this.until = Date.now() + (given.expiresInSeconds - 120) * 1000;
      } catch (error) {
        if (!(error instanceof ApiError)) throw error;
        if (error.status === 409)
          throw new Error("Connect Google Drive again.", { cause: error });
        // Our server or Google is busy: as good as no answer.
        if (error.status === 429 || error.status >= 500)
          throw new TypeError("No token", { cause: error });
        throw error;
      }
    }
    return this.send(url, {
      ...init,
      signal,
      headers: { ...init.headers, Authorization: `Bearer ${this.token}` },
    });
  }

  private folder(path: string[], signal?: AbortSignal): Promise<string> {
    const key = path.join("/");
    let id = this.folders.get(key);
    if (!id) {
      id = this.findFolder(path, signal);
      this.folders.set(key, id);
      id.catch(() => this.folders.delete(key));
    }
    return id;
  }

  private async findFolder(path: string[], signal?: AbortSignal) {
    const name = path[path.length - 1]!;
    const parent =
      path.length > 1 ? await this.folder(path.slice(0, -1), signal) : null;
    const quoted = name.replace(/[\\']/g, "\\$&");
    const query = new URLSearchParams({
      q: `name='${quoted}' and mimeType='${FOLDER}' and trashed=false${parent ? ` and '${parent}' in parents` : ""}`,
      fields: "files(id)",
      pageSize: "1",
    });
    const found = (await (
      await this.request(`${FILES}?${query}`, {}, signal)
    ).json()) as { files?: { id: string }[] };
    if (found.files?.[0]) return found.files[0].id;
    const made = await this.request(
      `${FILES}?fields=id`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          name,
          mimeType: FOLDER,
          ...(parent ? { parents: [parent] } : {}),
        }),
      },
      signal,
    );
    return ((await made.json()) as { id: string }).id;
  }

  /** A new file under "Beacon Remote" in the person's Drive. */
  async sink(
    folder: string[],
    name: string,
    size: number,
    signal?: AbortSignal,
  ): Promise<DriveSink> {
    let parent = await this.folder([TOP, ...folder], signal);
    // Without a type Google finds it out itself, so pictures and documents open in Drive.
    const describe = () => JSON.stringify({ name, parents: [parent] });
    if (size === 0)
      return {
        write: async () => undefined,
        finish: async () => {
          await this.request(
            `${FILES}?fields=id`,
            {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: describe(),
            },
            signal,
          );
        },
        discard: async () => undefined,
      };
    const start = () =>
      this.request(
        `${UPLOAD}?uploadType=resumable&fields=id`,
        {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "X-Upload-Content-Length": String(size),
          },
          body: describe(),
        },
        signal,
      );
    let begun: Response;
    try {
      begun = await start();
    } catch (error) {
      if (signal?.aborted) throw error;
      // The folder may have been deleted in Drive since it was found.
      this.folders.clear();
      parent = await this.folder([TOP, ...folder], signal);
      begun = await start();
    }
    const session = begun.headers.get("Location");
    if (!session) throw new Error("Google Drive did not answer.");

    let held: Uint8Array[] = [];
    let holding = 0;
    let at = 0;
    let complete = false;
    const join = () => {
      const all = new Uint8Array(holding);
      let offset = 0;
      for (const part of held) {
        all.set(part, offset);
        offset += part.length;
      }
      return all;
    };
    /** Sends one piece, from wherever Google has it up to. */
    const deliver = async (piece: Uint8Array<ArrayBuffer>) => {
      const from = at;
      const end = from + piece.length;
      let tries = 0;
      // After trouble Google is asked first how far it got.
      let unsure = false;
      while (at < end && !complete) {
        let response: Response | null = null;
        try {
          response = await this.send(session, {
            method: "PUT",
            signal,
            headers: {
              "Content-Range": unsure
                ? `bytes */${size}`
                : `bytes ${at}-${end - 1}/${size}`,
            },
            body: unsure ? null : piece.subarray(at - from),
          });
        } catch (error) {
          if (signal?.aborted) throw error;
        }
        if (response?.ok) {
          complete = true;
          at = size;
          return;
        }
        if (response?.status === 308) {
          const range = /-(\d+)$/.exec(response.headers.get("Range") ?? "");
          const has = range ? Number(range[1]) + 1 : 0;
          if (has < from || has > end)
            throw new Error("Google lost part of this file. Try again.");
          unsure = false;
          if (has > at) {
            at = has;
            tries = 0;
            continue;
          }
        } else {
          const why = response && (await refusal(response));
          if (why) throw new Error(why);
          unsure = true;
        }
        if (++tries >= MAX_TRIES)
          throw new Error("Google Drive did not answer.");
        await this.wait(backOff(tries), signal);
      }
    };
    return {
      write: async (bytes) => {
        held.push(bytes);
        holding += bytes.length;
        // The last piece waits for finish(), so a file that did not arrive whole never appears.
        while (holding > PIECE) {
          const all = join();
          const rest = all.slice(PIECE);
          await deliver(all.slice(0, PIECE));
          held = [rest];
          holding = rest.length;
        }
      },
      finish: async () => {
        await deliver(join());
        if (!complete) throw new Error("Google Drive did not keep this file.");
      },
      discard: async () => {
        held = [];
        if (!complete)
          await this.send(session, { method: "DELETE" }).catch(() => undefined);
      },
    };
  }
}

function backOff(tries: number) {
  return Math.min(16_000, 500 * 2 ** tries) * (0.75 + Math.random() / 2);
}

export const googleDrive = new GoogleDrive();

/** A file this page already holds, for the list of files being copied. */
export function driveCopy(
  file: Blob,
  name: string,
  drive: GoogleDrive = googleDrive,
): Copy {
  return {
    direction: "down",
    name,
    folder: [],
    size: file.size,
    async run(signal, progress) {
      const sink = await drive.sink([], name, file.size, signal);
      try {
        for (let at = 0; at < file.size; at += PIECE) {
          signal.throwIfAborted();
          await sink.write(
            new Uint8Array(await file.slice(at, at + PIECE).arrayBuffer()),
          );
          progress(at);
        }
        await sink.finish();
        return { status: "done", note: "Saved to Google Drive" };
      } catch (error) {
        await sink.discard();
        throw error;
      }
    },
  };
}
