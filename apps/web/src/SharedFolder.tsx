import { useState } from "react";
import type { DriveEntry } from "./drive-client.js";

/** What the person is asked about before it happens, in place of the row it concerns. */
type Asking =
  | { kind: "delete"; name: string }
  | { kind: "rename"; name: string }
  | { kind: "new" };

/** The folder the computer's owner shared, with its questions asked in the list itself rather than in browser pop-ups. */
export function SharedFolder({
  entries,
  onDownload,
  onDelete,
  onRename,
  onNewFolder,
}: {
  entries: DriveEntry[];
  onDownload: (entry: DriveEntry) => void;
  onDelete: (name: string) => void;
  onRename: (from: string, to: string) => void;
  onNewFolder: (name: string) => void;
}) {
  const [asking, setAsking] = useState<Asking | null>(null);
  const [draft, setDraft] = useState("");
  const close = () => setAsking(null);
  const naming = (
    label: string,
    action: string,
    save: (name: string) => void,
  ) => (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        const name = draft.trim();
        if (!name) return;
        close();
        save(name);
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          close();
        }
      }}
    >
      <input
        autoFocus
        aria-label={label}
        maxLength={255}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
      />
      <button className="viewer-control" type="submit" disabled={!draft.trim()}>
        {action}
      </button>
      <button className="viewer-control" type="button" onClick={close}>
        Cancel
      </button>
    </form>
  );
  return (
    <>
      <ul data-g="files" aria-label="Shared folder">
        {entries.map((entry) => (
          <li key={entry.name}>
            {asking?.kind === "delete" && asking.name === entry.name ? (
              <div role="group" aria-label={`Delete ${entry.name}?`}>
                <p>
                  Delete {entry.name} from the shared folder? This cannot be
                  undone.
                </p>
                <button
                  autoFocus
                  className="viewer-control"
                  type="button"
                  onClick={close}
                >
                  Keep
                </button>
                <button
                  className="viewer-control"
                  type="button"
                  onClick={() => {
                    close();
                    onDelete(entry.name);
                  }}
                >
                  Delete
                </button>
              </div>
            ) : asking?.kind === "rename" && asking.name === entry.name ? (
              naming(`New name for ${entry.name}`, "Rename", (to) => {
                if (to !== entry.name) onRename(entry.name, to);
              })
            ) : (
              <>
                {entry.name}
                {entry.isDir ? "/" : ""}{" "}
                {!entry.isDir && (
                  <button
                    className="viewer-control"
                    onClick={() => onDownload(entry)}
                  >
                    Download {entry.name}
                  </button>
                )}{" "}
                <button
                  className="viewer-control"
                  onClick={() =>
                    setAsking({ kind: "delete", name: entry.name })
                  }
                >
                  Delete {entry.name}
                </button>
                <button
                  className="viewer-control"
                  onClick={() => {
                    setDraft(entry.name);
                    setAsking({ kind: "rename", name: entry.name });
                  }}
                >
                  Rename {entry.name}
                </button>
              </>
            )}
          </li>
        ))}
      </ul>
      {asking?.kind === "new" ? (
        <div data-g="files">
          {naming("New folder name", "Create folder", onNewFolder)}
        </div>
      ) : (
        <button
          data-g="files"
          className="viewer-control"
          onClick={() => {
            setDraft("");
            setAsking({ kind: "new" });
          }}
        >
          New folder
        </button>
      )}
    </>
  );
}
