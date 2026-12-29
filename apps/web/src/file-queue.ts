// The list of files being copied, both ways, one at a time. Each has its own progress, Cancel and Try again; a file that
// fails does not stop the rest. When the connection is lost the list waits and carries on once it is back.

export type Job = {
  id: number;
  /** "up" goes to the computer, "down" comes from it. */
  direction: "up" | "down";
  name: string;
  /** The folders it sits in, within what was chosen. */
  folder: string[];
  size: number;
  done: number;
  status: "waiting" | "active" | "done" | "failed" | "cancelled";
  note?: string;
};
export type Outcome = {
  /** "interrupted" is a lost connection: the file waits and is tried again. */
  status: "done" | "failed" | "cancelled" | "interrupted";
  note?: string;
};
export type Copy = Pick<Job, "direction" | "name" | "folder" | "size"> & {
  run(signal: AbortSignal, progress: (done: number) => void): Promise<Outcome>;
};
type Entry = { job: Job; copy: Copy; abort: AbortController; lost: number };

/** A file whose copying keeps ending with the connection may be the cause, so it does not go on for ever. */
const MAX_LOST = 5;

/** How often progress is shown, so thousands of small steps do not redraw the page each time. */
const SHOW_EVERY_MS = 100;

export class FileQueue {
  private entries: Entry[] = [];
  private next = 1;
  private running = false;
  private held = false;
  private closed = false;
  private shown = 0;

  constructor(private readonly changed: (jobs: Job[]) => void) {}

  add(copies: Copy[]): void {
    for (const copy of copies) {
      const { direction, name, folder, size } = copy;
      this.entries.push({
        job: {
          id: this.next++,
          direction,
          name,
          folder,
          size,
          done: 0,
          status: "waiting",
        },
        copy,
        abort: new AbortController(),
        lost: 0,
      });
    }
    this.held = false;
    this.show();
    void this.pump();
  }

  /** The connection is back. */
  resume(): void {
    this.held = false;
    void this.pump();
  }

  cancel(id?: number): void {
    for (const entry of this.entries) {
      if (id !== undefined && entry.job.id !== id) continue;
      if (entry.job.status === "waiting") entry.job.status = "cancelled";
      else if (entry.job.status === "active") entry.abort.abort();
    }
    this.show();
  }

  /** Tries one file again, or everything that failed. */
  retry(id?: number): void {
    for (const entry of this.entries) {
      if (
        id === undefined ? entry.job.status !== "failed" : entry.job.id !== id
      )
        continue;
      if (entry.job.status !== "failed" && entry.job.status !== "cancelled")
        continue;
      entry.abort = new AbortController();
      entry.lost = 0;
      entry.job = { ...entry.job, status: "waiting", done: 0, note: undefined };
    }
    this.resume();
    this.show();
  }

  clearFinished(): void {
    this.entries = this.entries.filter(
      ({ job }) => job.status === "waiting" || job.status === "active",
    );
    this.show();
  }

  /** The session ended: nothing more is copied. */
  close(): void {
    this.closed = true;
    this.cancel();
  }

  private show(): void {
    this.shown = Date.now();
    this.changed(this.entries.map(({ job }) => ({ ...job })));
  }

  private async pump(): Promise<void> {
    if (this.running) return;
    this.running = true;
    try {
      while (!this.held && !this.closed) {
        const entry = this.entries.find(({ job }) => job.status === "waiting");
        if (!entry) return;
        const { job, abort } = entry;
        job.status = "active";
        job.note = undefined;
        job.done = 0;
        this.show();
        let outcome: Outcome;
        try {
          outcome = await entry.copy.run(abort.signal, (done) => {
            job.done = done;
            if (Date.now() - this.shown >= SHOW_EVERY_MS) this.show();
          });
        } catch (error) {
          outcome = {
            status: "failed",
            note: error instanceof Error ? error.message : undefined,
          };
        }
        if (abort.signal.aborted) outcome = { status: "cancelled" };
        // Only a copy that had begun counts; waiting for the connection does not.
        if (outcome.status === "interrupted" && job.done > 0) entry.lost++;
        if (entry.lost >= MAX_LOST)
          outcome = {
            status: "failed",
            note: "The connection was lost each time.",
          };
        if (outcome.status === "interrupted") {
          job.status = "waiting";
          job.note = "Waiting for the connection";
          this.held = true;
        } else {
          job.status = outcome.status;
          job.note = outcome.note;
          if (outcome.status === "done") job.done = job.size;
        }
        this.show();
      }
    } finally {
      this.running = false;
    }
  }
}

/** While nothing is connected the list is out of sight; this says that it is kept. */
export function filesWaiting(jobs: readonly Job[]): string {
  const left = jobs.filter(
    (job) => job.status === "waiting" || job.status === "active",
  ).length;
  if (!left) return "";
  return left === 1 ? "1 file waits for you." : `${left} files wait for you.`;
}

/** One line for the whole list, or nothing when it is empty. */
export function queueSummary(jobs: readonly Job[]): string {
  if (!jobs.length) return "";
  const count = (status: Job["status"]) =>
    jobs.filter((job) => job.status === status).length;
  const left = count("waiting") + count("active");
  const failed = count("failed");
  const parts = [
    left > 0
      ? `${count("done")} of ${jobs.length - count("cancelled")} copied`
      : `${count("done")} copied`,
  ];
  if (failed) parts.push(`${failed} failed`);
  if (count("cancelled")) parts.push(`${count("cancelled")} cancelled`);
  return parts.join(" · ");
}
