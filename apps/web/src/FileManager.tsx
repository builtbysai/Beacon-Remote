import { useCallback, useEffect, useRef, useState } from "react";
import { keep, keptFolder } from "./tab-memory.js";
import {
  type DriveClient,
  type DriveEntry,
  DriveRefused,
  driveOps,
} from "./drive-client.js";
import {
  chosenFiles,
  filesIn,
  type LocalFile,
  type LocalFolder,
  saveCopies,
  sendCopies,
  sharedFilesIn,
  type SharedFile,
} from "./file-copy.js";
import {
  askToTell,
  canAskToTell,
  copyDone,
  tellCopyDone,
} from "./copy-done.js";
import { FileQueue, type Job, queueSummary } from "./file-queue.js";
import {
  copyComputers,
  copyLine,
  type DeviceCopies,
  toPlace,
  waitingHalves,
} from "./device-copies.js";
import type { FileSender } from "./file-transfer.js";
import { googleDrive } from "./google-drive.js";
import { type DriveLink, DriveWaiting } from "./GoogleDrive.js";

/** Rows shown of a long list; the summary counts them all. */
const ROWS = 200;

/** The list of files being copied, for as long as this view is open. */
export function useFileQueue() {
  const [jobs, setJobs] = useState<Job[]>([]);
  const before = useRef<Job[]>([]);
  useEffect(() => {
    const said = copyDone(before.current, jobs);
    before.current = jobs;
    if (said) void tellCopyDone(said).catch(() => undefined);
  }, [jobs]);
  const queue = useRef<FileQueue | null>(null);
  queue.current ??= new FileQueue(setJobs);
  useEffect(() => {
    queue.current ??= new FileQueue(setJobs);
    return () => {
      queue.current?.close();
      queue.current = null;
    };
  }, []);
  return { queue, jobs };
}

export function fileSize(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = -1;
  do {
    value /= 1000;
    unit++;
  } while (value >= 999.5 && unit < units.length - 1);
  return `${value >= 10 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

type Row = { name: string; isDir: boolean; size?: number };
const byName = (a: Row, b: Row) =>
  Number(b.isDir) - Number(a.isDir) ||
  a.name.localeCompare(b.name, undefined, { numeric: true });

function FileList({
  label,
  top,
  path,
  rows,
  chosen,
  onChosen,
  onOpen,
}: {
  label: string;
  /** What the folder itself is called, before the folders opened inside it. */
  top: string;
  path: string[];
  rows: Row[];
  chosen: ReadonlySet<string>;
  onChosen: (names: Set<string>) => void;
  onOpen: (path: string[]) => void;
}) {
  return (
    <>
      <nav className="files-path" aria-label={`${label}: where you are`}>
        {[top, ...path].map((name, depth) => (
          <button
            key={depth}
            type="button"
            disabled={depth === path.length}
            onClick={() => onOpen(path.slice(0, depth))}
          >
            {name}
          </button>
        ))}
      </nav>
      {rows.length === 0 ? (
        <p>This folder is empty.</p>
      ) : (
        <ul className="files-list" aria-label={label}>
          {rows.map((row) => (
            <li key={row.name}>
              <input
                type="checkbox"
                aria-label={`Choose ${row.name}`}
                checked={chosen.has(row.name)}
                onChange={(event) => {
                  const next = new Set(chosen);
                  if (event.target.checked) next.add(row.name);
                  else next.delete(row.name);
                  onChosen(next);
                }}
              />
              {row.isDir ? (
                <button
                  type="button"
                  className="files-open"
                  onClick={() => onOpen([...path, row.name])}
                >
                  {row.name}/
                </button>
              ) : (
                <span title={row.name}>{row.name}</span>
              )}
              <small>
                {row.isDir || row.size === undefined ? "" : fileSize(row.size)}
              </small>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

export function FileManager({
  sender,
  canSend,
  onAskToSend,
  drive,
  hasDrive,
  onAskForFolder,
  google,
  queue,
  jobs,
  copies,
  onClose,
  alone,
  place,
}: {
  sender: () => FileSender | null;
  canSend: boolean;
  /** Asks the computer to allow file transfer; left out when it cannot be asked for. */
  onAskToSend?: () => void;
  drive: () => DriveClient | null;
  hasDrive: boolean;
  /** Asks the computer to share a folder; left out when it cannot be asked for. */
  onAskForFolder?: () => void;
  google: DriveLink;
  queue: { current: FileQueue | null };
  jobs: Job[];
  /** Copies straight to another computer (ADR 0119). */
  copies: DeviceCopies;
  onClose: () => void;
  /** Shown instead of the desktop (ADR 0104): the way to the desktop, and out. */
  alone?: { onShowDesktop: () => void; onEnd: () => void };
  /** The computer, so its shared folder opens where it was left in this tab. */
  place?: string;
}) {
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const attempt = async (work: () => Promise<void>) => {
    setError("");
    setBusy(true);
    try {
      await work();
    } catch (failure) {
      // Closing the browser's folder picker is not a failure.
      if ((failure as DOMException).name !== "AbortError")
        setError(
          failure instanceof Error ? failure.message : "That did not work.",
        );
    } finally {
      setBusy(false);
    }
  };

  // This device: one folder, picked with the browser's own picker, where the browser has one.
  const picker = (
    window as unknown as {
      showDirectoryPicker?: () => Promise<LocalFolder>;
    }
  ).showDirectoryPicker;
  const [home, setHome] = useState<LocalFolder[]>([]);
  const [localRows, setLocalRows] = useState<Row[]>([]);
  const [localChosen, setLocalChosen] = useState<Set<string>>(new Set());
  const here = home[home.length - 1] ?? null;
  const showLocal = async (folders: LocalFolder[]) => {
    const rows: Row[] = [];
    for await (const handle of folders[folders.length - 1]!.values())
      rows.push(
        handle.kind === "directory"
          ? { name: handle.name, isDir: true }
          : {
              name: handle.name,
              isDir: false,
              size: (await handle.getFile()).size,
            },
      );
    setHome(folders);
    setLocalRows(rows.sort(byName));
    setLocalChosen(new Set());
  };
  const send = (files: LocalFile[]) => {
    if (files.length) queue.current?.add(sendCopies(files, sender));
    else setError("There are no files in there.");
  };
  const sendChosen = async () => {
    const files: LocalFile[] = [];
    for (const row of localRows) {
      if (!localChosen.has(row.name)) continue;
      if (row.isDir)
        await filesIn(
          (await here!.getDirectoryHandle(row.name)) as unknown as LocalFolder,
          [row.name],
          files,
        );
      else
        files.push({
          file: await (await here!.getFileHandle(row.name)).getFile(),
          folder: [],
        });
    }
    send(files);
    setLocalChosen(new Set());
  };

  // The computer: the folder its owner shared.
  const [path, setPath] = useState<string[]>([]);
  const [rows, setRows] = useState<DriveEntry[] | null>(null);
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const [mayChange, setMayChange] = useState(false);
  const [asking, setAsking] = useState<"delete" | "rename" | "new" | null>(
    null,
  );
  const [draft, setDraft] = useState("");
  const client = () => {
    const current = drive();
    if (!current) throw new Error("The shared folder is not connected.");
    return current;
  };
  // Asked for the folder: it opens by itself once they have chosen it, which is when it can no longer be asked for.
  const asked = useRef(false);
  const open = async (to: string[]) => {
    asked.current = false;
    try {
      const list = await client().list(to);
      setPath(to);
      if (place) keep(`files:${place}`, to.length ? JSON.stringify(to) : "");
      setRows(list.sort(byName));
      setMayChange(client().mayChange);
      setChosen(new Set());
      setAsking(null);
    } catch (failure) {
      if (
        failure instanceof DriveRefused &&
        (failure.reason === "not-permitted" || failure.reason === "no-folder")
      ) {
        setRows(null);
        if (onAskForFolder) {
          onAskForFolder();
          asked.current = true;
          return;
        }
      }
      throw failure;
    }
  };
  const saveChosen = async (toGoogle: boolean) => {
    // Asked while this click still counts as one, before any waiting.
    if (toGoogle) await google.ready();
    else if (
      here?.requestPermission &&
      (await here.requestPermission({ mode: "readwrite" })) !== "granted"
    )
      throw new Error("Allow changes to your folder to save files in it.");
    const files: SharedFile[] = [];
    for (const row of rows ?? []) {
      if (!chosen.has(row.name)) continue;
      const at = [...path, row.name];
      if (row.isDir) await sharedFilesIn(client(), at, [row.name], files);
      else files.push({ path: at, folder: [], size: row.size });
    }
    if (!files.length) throw new Error("There are no files in there.");
    queue.current?.add(saveCopies(files, drive, toGoogle ? googleDrive : here));
    setChosen(new Set());
  };
  const change = (work: () => Promise<unknown>) =>
    attempt(async () => {
      setAsking(null);
      await work();
      await open(path);
    });

  // Opening the folder goes back to where it was left in this tab, or to its top if that is gone.
  const openLast = async () => {
    const last = keptFolder(place);
    if (last.length)
      try {
        await open(last);
        return;
      } catch {
        // Moved or deleted since: the top of the folder instead.
      }
    await open([]);
  };
  const openTop = useRef(() => {});
  openTop.current = () => void attempt(openLast);
  const mayAsk = Boolean(onAskForFolder);
  useEffect(() => {
    if (asked.current && !mayAsk) openTop.current();
  }, [mayAsk]);

  // Files that arrived in the folder shown here appear in it.
  const saved = jobs.filter(
    (job) => job.direction === "down" && job.status === "done",
  ).length;
  const refresh = useRef(showLocal);
  refresh.current = showLocal;
  const folders = useRef(home);
  folders.current = home;
  useEffect(() => {
    if (!saved || !folders.current.length) return;
    // Once they stop arriving, so a folder of many files is not listed for each one.
    const timer = setTimeout(
      () => void refresh.current(folders.current).catch(() => undefined),
      500,
    );
    return () => clearTimeout(timer);
  }, [saved]);

  const fileField = useRef<HTMLInputElement>(null);
  const folderField = useRef<HTMLInputElement>(null);
  const asFolderField = useCallback((field: HTMLInputElement | null) => {
    folderField.current = field;
    // Not among React's own attributes.
    field?.setAttribute("webkitdirectory", "");
  }, []);
  const closeButton = useRef<HTMLButtonElement>(null);
  useEffect(() => closeButton.current?.focus(), []);
  const one = chosen.size === 1 ? [...chosen][0]! : null;
  const folderChosen = (rows ?? []).some(
    (row) => row.isDir && chosen.has(row.name),
  );
  const computers = copyComputers();
  const targets = copies.said?.on
    ? computers.filter((one) => one.id !== copies.said!.machine)
    : [];
  const [target, setTarget] = useState("");
  const to = targets.find((one) => one.id === target) ?? targets[0];
  const halves = waitingHalves();
  const [choose, setChoose] = useState(false);
  const arriving = copies.said ? toPlace(copies.said.machine) : [];
  const [canTell, setCanTell] = useState(canAskToTell);
  const again = jobs.some((job) => job.status === "failed");
  const running = jobs.some(
    (job) => job.status === "waiting" || job.status === "active",
  );
  // What is being copied first, then the newest.
  const shown = [
    ...jobs.filter((job) => job.status === "active"),
    ...jobs.filter((job) => job.status === "failed"),
    ...jobs.filter((job) => job.status === "waiting"),
    ...jobs
      .filter((job) => job.status === "done" || job.status === "cancelled")
      .reverse(),
  ].slice(0, ROWS);

  return (
    <section
      className="files-panel"
      data-private="files"
      role="dialog"
      aria-label="Files"
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          if (!alone) onClose();
        }
      }}
    >
      <header>
        <h2>Files</h2>
        {alone ? (
          <span className="files-alone">
            <button
              ref={closeButton}
              type="button"
              className="secondary"
              onClick={alone.onShowDesktop}
            >
              Show desktop
            </button>
            <button type="button" className="secondary" onClick={alone.onEnd}>
              End
            </button>
          </span>
        ) : (
          <button
            ref={closeButton}
            type="button"
            className="viewer-panel-close"
            aria-label="Close files"
            onClick={onClose}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M4 4l8 8M12 4l-8 8" />
            </svg>
          </button>
        )}
      </header>
      {error && <p role="alert">{error}</p>}
      <DriveWaiting drive={google} />
      <div className="files-sides">
        <div>
          <h3>This device</h3>
          {canSend ? (
            <>
              <p>Files you send arrive in Downloads › Beacon Remote.</p>
              <div className="files-actions">
                <button
                  type="button"
                  onClick={() => fileField.current?.click()}
                >
                  Send files…
                </button>
                {sender()?.folders && (
                  <button
                    type="button"
                    className="secondary"
                    onClick={() => folderField.current?.click()}
                  >
                    Send a folder…
                  </button>
                )}
              </div>
              {[fileField, asFolderField].map((field, index) => (
                <input
                  key={index}
                  ref={field}
                  type="file"
                  multiple
                  hidden
                  onChange={(event) => {
                    const picked = Array.from(event.currentTarget.files ?? []);
                    event.currentTarget.value = "";
                    if (picked.length)
                      void attempt(async () => send(chosenFiles(picked)));
                  }}
                />
              ))}
            </>
          ) : onAskToSend ? (
            <>
              <p>Not allowed yet.</p>
              <button type="button" onClick={onAskToSend}>
                Ask to send files
              </button>
            </>
          ) : (
            <p>Not allowed for this connection.</p>
          )}
          {here && (
            <>
              <FileList
                label="This device"
                top={home[0]!.name}
                path={home.slice(1).map((folder) => folder.name)}
                rows={localRows}
                chosen={localChosen}
                onChosen={setLocalChosen}
                onOpen={(to) =>
                  void attempt(async () => {
                    if (to.length < home.length)
                      return showLocal(home.slice(0, to.length + 1));
                    const inside = await here.getDirectoryHandle(
                      to[to.length - 1]!,
                    );
                    return showLocal([
                      ...home,
                      inside as unknown as LocalFolder,
                    ]);
                  })
                }
              />
              <button
                type="button"
                disabled={!canSend || busy || localChosen.size === 0}
                onClick={() => void attempt(sendChosen)}
              >
                Send chosen
              </button>
            </>
          )}
          {picker && (
            <button
              type="button"
              className="secondary"
              disabled={busy}
              onClick={() =>
                void attempt(async () => showLocal([await picker.call(window)]))
              }
            >
              {here ? "Show another folder…" : "Show a folder here…"}
            </button>
          )}
        </div>
        {hasDrive && (
          <div>
            <h3>The computer</h3>
            {rows === null ? (
              <>
                {onAskForFolder && <p>They pick which folder you see.</p>}
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void attempt(openLast)}
                >
                  Open shared folder
                </button>
              </>
            ) : (
              <>
                <FileList
                  label="Computer’s shared folder"
                  top="Shared folder"
                  path={path}
                  rows={rows}
                  chosen={chosen}
                  onChosen={setChosen}
                  onOpen={(to) => void attempt(() => open(to))}
                />
                <div className="files-actions">
                  <button
                    type="button"
                    disabled={
                      busy || chosen.size === 0 || (folderChosen && !here)
                    }
                    onClick={() => void attempt(() => saveChosen(false))}
                  >
                    {here ? `Save to ${here.name}` : "Download chosen"}
                  </button>
                  {google.available && (
                    <button
                      type="button"
                      className="secondary"
                      disabled={busy || chosen.size === 0}
                      onClick={() => void attempt(() => saveChosen(true))}
                    >
                      Save to Google Drive
                    </button>
                  )}
                  <button
                    type="button"
                    className="secondary"
                    disabled={busy}
                    onClick={() => void attempt(() => open(path))}
                  >
                    Refresh
                  </button>
                </div>
                {chosen.size > 0 &&
                  copies.said &&
                  (to ? (
                    <div className="files-actions">
                      {targets.length > 1 && (
                        <select
                          aria-label="Copy to which device"
                          value={to.id}
                          onChange={(event) => setTarget(event.target.value)}
                        >
                          {targets.map((one) => (
                            <option key={one.id} value={one.id}>
                              {one.name}
                            </option>
                          ))}
                        </select>
                      )}
                      <button
                        type="button"
                        className="secondary"
                        disabled={busy}
                        onClick={() =>
                          void attempt(async () => {
                            await copies.copy(
                              to,
                              [...chosen].map((file) => [...path, file]),
                              choose,
                            );
                            setChosen(new Set());
                          })
                        }
                      >
                        Copy to {to.name}
                      </button>
                      <label className="files-choose">
                        <input
                          type="checkbox"
                          checked={choose}
                          onChange={(event) => setChoose(event.target.checked)}
                        />
                        Choose the folder there
                      </label>
                    </div>
                  ) : (
                    <p>
                      To copy to another device, turn on “Copies between my
                      devices” in both apps and open the other one once.
                    </p>
                  ))}
                {folderChosen && !here && (
                  <p>
                    {picker
                      ? "To download a folder, choose one under This device first."
                      : "Use Chrome or Edge to download whole folders."}
                  </p>
                )}
                {mayChange && asking === null && (
                  <div className="files-actions">
                    <button
                      type="button"
                      className="secondary"
                      onClick={() => {
                        setDraft("");
                        setAsking("new");
                      }}
                    >
                      New folder
                    </button>
                    {one !== null && (
                      <>
                        <button
                          type="button"
                          className="secondary"
                          onClick={() => {
                            setDraft(one);
                            setAsking("rename");
                          }}
                        >
                          Rename
                        </button>
                        <button
                          type="button"
                          className="secondary"
                          onClick={() => setAsking("delete")}
                        >
                          Delete
                        </button>
                      </>
                    )}
                  </div>
                )}
                {mayChange && asking === "delete" && one !== null && (
                  <div role="group" aria-label={`Delete ${one}?`}>
                    <p>
                      Delete {one} from the computer? This cannot be undone.
                    </p>
                    <div className="files-actions">
                      <button
                        autoFocus
                        type="button"
                        className="secondary"
                        onClick={() => setAsking(null)}
                      >
                        Keep
                      </button>
                      <button
                        type="button"
                        onClick={() =>
                          void change(() =>
                            driveOps.remove(client(), [...path, one]),
                          )
                        }
                      >
                        Delete
                      </button>
                    </div>
                  </div>
                )}
                {mayChange &&
                  (asking === "new" ||
                    (asking === "rename" && one !== null)) && (
                    <form
                      onSubmit={(event) => {
                        event.preventDefault();
                        const name = draft.trim();
                        if (!name || name === one) return setAsking(null);
                        void change(() =>
                          asking === "new"
                            ? driveOps.mkdir(client(), [...path, name])
                            : driveOps.rename(
                                client(),
                                [...path, one!],
                                [...path, name],
                              ),
                        );
                      }}
                    >
                      <input
                        autoFocus
                        aria-label={
                          asking === "new"
                            ? "New folder name"
                            : `New name for ${one}`
                        }
                        maxLength={255}
                        value={draft}
                        onChange={(event) => setDraft(event.target.value)}
                      />
                      <div className="files-actions">
                        <button type="submit" disabled={!draft.trim()}>
                          {asking === "new" ? "Create folder" : "Rename"}
                        </button>
                        <button
                          type="button"
                          className="secondary"
                          onClick={() => setAsking(null)}
                        >
                          Cancel
                        </button>
                      </div>
                    </form>
                  )}
              </>
            )}
          </div>
        )}
      </div>
      {copies.said?.picks && (
        <div
          className="files-jobs"
          role="group"
          aria-label="Send from this phone"
        >
          <h3>Send from this phone</h3>
          {to ? (
            <div className="files-actions">
              {targets.length > 1 && (
                <select
                  aria-label="Send to which device"
                  value={to.id}
                  onChange={(event) => setTarget(event.target.value)}
                >
                  {targets.map((one) => (
                    <option key={one.id} value={one.id}>
                      {one.name}
                    </option>
                  ))}
                </select>
              )}
              <button
                type="button"
                disabled={busy}
                onClick={() => void attempt(() => copies.pick(to))}
              >
                Choose a file for {to.name}
              </button>
              <p>
                The phone asks for the file. It goes straight to {to.name}, not
                through this page.
              </p>
            </div>
          ) : (
            <p>
              To send to another device, turn on “Copies between my devices” in
              both apps and open the other one once.
            </p>
          )}
        </div>
      )}
      {copies.error && <p role="alert">{copies.error}</p>}
      {arriving.length > 0 && (
        <div className="files-jobs" role="group" aria-label="Choose a folder">
          <h3>
            {arriving.length === 1
              ? arriving[0]!.choose || "A file"
              : `${arriving.length} files or folders`}{" "}
            from{" "}
            {computers.find((one) => one.id === arriving[0]!.from)?.name ??
              "another computer"}
          </h3>
          <div className="files-actions">
            {mayChange && (
              <button
                type="button"
                disabled={busy}
                onClick={() => void attempt(() => copies.place(path))}
              >
                Put in {path[path.length - 1] ?? "the shared folder"}
              </button>
            )}
            <button
              type="button"
              className="secondary"
              disabled={busy}
              onClick={() => void attempt(() => copies.place())}
            >
              Put in Downloads › Beacon Remote
            </button>
          </div>
          {!mayChange && hasDrive && (
            <p>
              Another folder needs a shared folder that may be changed, open
              above.
            </p>
          )}
        </div>
      )}
      {copies.said && copies.said.copies.length > 0 && (
        <div className="files-jobs">
          <h3>Between your devices</h3>
          <ul aria-label="Copies between your devices">
            {copies.said.copies.map((copy) => (
              <li key={copy.link}>
                <span title={copy.name}>
                  {copy.sends ? "↑" : "↓"} {copy.name || "A file"}
                </span>
                <small>
                  {copyLine(copy, [...computers, ...copies.names], halves)}
                </small>
                <button
                  type="button"
                  className="secondary"
                  aria-label={
                    copy.state === "waiting" ||
                    copy.state === "choose" ||
                    copy.state === "copying"
                      ? `Stop copying ${copy.name || "the file"}`
                      : `Remove ${copy.name || "the file"} from the list`
                  }
                  onClick={() => void attempt(() => copies.stop(copy.link))}
                >
                  ×
                </button>
                {copy.state === "copying" && (
                  <progress max={copy.size || 1} value={copy.sent} />
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
      {jobs.length > 0 && (
        <div className="files-jobs">
          <h3 role="status">{queueSummary(jobs)}</h3>
          <div className="files-actions">
            {again && (
              <button type="button" onClick={() => queue.current?.retry()}>
                Try failed again
              </button>
            )}
            {running ? (
              <button
                type="button"
                className="secondary"
                onClick={() => queue.current?.cancel()}
              >
                Cancel all
              </button>
            ) : (
              <button
                type="button"
                className="secondary"
                onClick={() => queue.current?.clearFinished()}
              >
                Clear list
              </button>
            )}
            {running && canTell && (
              <button
                type="button"
                className="secondary"
                onClick={() =>
                  void askToTell().then(() => setCanTell(canAskToTell()))
                }
              >
                Tell me when it is done
              </button>
            )}
          </div>
          <ul>
            {shown.map((job) => (
              <li key={job.id}>
                <span title={[...job.folder, job.name].join("/")}>
                  {job.direction === "up" ? "↑" : "↓"}{" "}
                  {[...job.folder, job.name].join("/")}
                </span>
                <small>
                  {job.note ??
                    (job.status === "active"
                      ? `${job.size ? Math.floor((job.done / job.size) * 100) : 0}% of ${fileSize(job.size)}`
                      : job.status === "waiting"
                        ? "Waiting"
                        : job.status === "done"
                          ? "Done"
                          : job.status === "failed"
                            ? "Failed"
                            : "Cancelled")}
                </small>
                {(job.status === "active" || job.status === "waiting") && (
                  <button
                    type="button"
                    className="secondary"
                    aria-label={`Cancel ${job.name}`}
                    onClick={() => queue.current?.cancel(job.id)}
                  >
                    ×
                  </button>
                )}
                {job.status === "active" && (
                  <progress max={job.size || 1} value={job.done} />
                )}
              </li>
            ))}
          </ul>
          {jobs.length > shown.length && (
            <p>and {jobs.length - shown.length} more</p>
          )}
        </div>
      )}
    </section>
  );
}
