import { useEffect, useState } from "react";
import { api, ApiError } from "./api.js";
import { BrowserApprovals } from "./ApprovedBrowsers.js";
import { MfaPanel } from "./MfaPanel.js";
import { SignInSettings } from "./SignInMethods.js";
import { TeamPanel } from "./TeamPanel.js";

type Notice = {
  kind: string;
  title: string;
  detail: string[];
  browser: string | null;
  at: string;
};

/**
 * Where "This wasn't me" in an email leads, once the owner has signed in: the change itself, then what to do about it.
 * Opening it changes nothing; every step waits for a press.
 */
export function NoticePage({ id }: { id: string }) {
  const [notice, setNotice] = useState<Notice | null>(null);
  const [missing, setMissing] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    api<Notice>(`account/notices/${id}`)
      .then((result) => live && setNotice(result))
      .catch(
        (failure: unknown) =>
          live &&
          setMissing(
            failure instanceof ApiError && failure.status === 404
              ? "This change is not on the account you are signed in to. If you have another account, sign in to that one. You can still check this one below."
              : "Could not load this change. You can still secure your account below.",
          ),
      );
    return () => {
      live = false;
    };
  }, [id]);
  async function run(work: () => Promise<string>) {
    setBusy(true);
    setError("");
    setDone("");
    try {
      setDone(await work());
    } catch {
      setError("That did not work. Please try again.");
    } finally {
      setBusy(false);
    }
  }
  const access =
    notice?.kind.startsWith("computer") || notice?.kind.startsWith("helper");
  return (
    <section className="workspace-page settings-page notice-page">
      <div className="workspace-page-heading">
        <h1>
          {notice?.title ?? (missing ? "Secure your account" : "Loading…")}
        </h1>
      </div>
      {notice && (
        <div className="quiet-panel">
          <ul className="notice-facts">
            {[
              ...notice.detail,
              notice.browser && `From ${notice.browser}`,
              new Date(notice.at).toLocaleString([], {
                dateStyle: "long",
                timeStyle: "short",
              }),
            ]
              .filter(Boolean)
              .map((line) => (
                <li key={line}>{line}</li>
              ))}
          </ul>
          <p>
            If this was you, there is nothing to do.{" "}
            <a href="#activity">See all activity</a>
          </p>
        </div>
      )}
      {missing && <p role="alert">{missing}</p>}
      <h2 className="notice-steps">If it wasn’t you</h2>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {done && (
        <p role="status" className="notice">
          {done}
        </p>
      )}
      <div className="quiet-panel">
        <h2>Sign out everyone else</h2>
        <p>Every browser except this one has to sign in again.</p>
        <button
          disabled={busy}
          onClick={() =>
            void run(async () => {
              await api("account/sessions/end-others", {});
              return "Every other browser was signed out.";
            })
          }
        >
          Sign out other browsers
        </button>
      </div>
      {access && (
        <>
          <div className="quiet-panel">
            <h2>Your computers</h2>
            <p>
              Remove any computer you don’t know. A computer’s Sharing tab lists
              the people who can help on it.
            </p>
            <a className="button secondary" href="#computers">
              Open computers
            </a>
          </div>
          <TeamPanel />
        </>
      )}
      <SignInSettings />
      <BrowserApprovals />
      <MfaPanel />
      <div className="quiet-panel">
        <h2>Choose a new password</h2>
        <p>
          We email you a link. Using it signs out every browser, this one too,
          so do this last.
        </p>
        <button
          disabled={busy}
          onClick={() =>
            void run(async () => {
              const { email } = await api<{ email: string }>("account");
              await api("account/recover/request", { email });
              return "A link to choose a new password is on its way.";
            })
          }
        >
          Email me a link
        </button>
      </div>
    </section>
  );
}
