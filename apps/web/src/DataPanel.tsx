import { useState, type FormEvent } from "react";
import { api } from "./api.js";
import { DriveSettings } from "./GoogleDrive.js";
import { ProofFields, proofFailure, proofOf, useProof } from "./Proof.js";

// Export and deletion of the account's own data. Both ask for the password again, and the authenticator
// code when two-step sign-in is on, so a borrowed browser session cannot take or erase the account.
export function DataPanel() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [exporting, setExporting] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const proof = useProof(exporting || deleting);
  const [errorAction, setErrorAction] = useState<"export" | "delete">("export");

  async function download(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const shown = proofOf(event.currentTarget);
    setBusy(true);
    setError("");
    setErrorAction("export");
    setNotice("");
    try {
      const data = await api<unknown>("account/export", shown);
      const url = URL.createObjectURL(
        new Blob([JSON.stringify(data, null, 2)], { type: "application/json" }),
      );
      const link = document.createElement("a");
      link.href = url;
      link.download = "beacon-remote-data.json";
      link.click();
      URL.revokeObjectURL(url);
      setNotice("Your export is ready.");
      setExporting(false);
    } catch (failure) {
      setError(proofFailure(failure, "The password or code did not work."));
    } finally {
      setBusy(false);
    }
  }

  async function erase(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const shown = {
      ...proofOf(event.currentTarget),
      confirm: String(new FormData(event.currentTarget).get("confirm") ?? ""),
    };
    setBusy(true);
    setError("");
    setErrorAction("delete");
    try {
      await api("account/delete", shown);
      window.location.hash = "#home";
      window.location.reload();
    } catch (failure) {
      setError(
        proofFailure(
          failure,
          "The password, code or confirmation did not work.",
        ),
      );
      setBusy(false);
    }
  }

  return (
    <div className="quiet-panel" id="settings-data">
      <h2>Your data</h2>
      {exporting ? (
        <form onSubmit={download} className="mfa-form">
          {proof && <ProofFields proof={proof} />}
          <button disabled={busy || !proof}>
            {busy && errorAction === "export"
              ? "Preparing download…"
              : "Download"}
          </button>
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => {
              setExporting(false);
              setError("");
            }}
          >
            Cancel
          </button>
        </form>
      ) : (
        <button
          className="secondary data-export"
          onClick={() => {
            setNotice("");
            setExporting(true);
          }}
        >
          Download my data…
        </button>
      )}
      {error && errorAction === "export" && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {notice && (
        <p role="status" className="notice">
          {notice}
        </p>
      )}
      <DriveSettings />
      <div className="settings-danger">
        <h2>Delete account</h2>
        {deleting ? (
          <form onSubmit={erase} className="mfa-form">
            <p>
              Removes your account, devices and history. It can’t be undone.
            </p>
            {proof && <ProofFields proof={proof} />}
            <label>
              Type DELETE to confirm
              <input
                name="confirm"
                autoComplete="off"
                pattern="DELETE"
                required
              />
            </label>
            <button className="danger" disabled={busy || !proof}>
              {busy && errorAction === "delete"
                ? "Deleting…"
                : "Delete my account"}
            </button>{" "}
            <button
              type="button"
              className="secondary"
              disabled={busy}
              onClick={() => setDeleting(false)}
            >
              Cancel
            </button>
          </form>
        ) : (
          <button className="secondary" onClick={() => setDeleting(true)}>
            Delete my account…
          </button>
        )}
      </div>
      {error && errorAction === "delete" && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </div>
  );
}
