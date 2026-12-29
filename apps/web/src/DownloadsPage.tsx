import { useInstall } from "./install-app.js";
import { useState, type ReactNode } from "react";
import { useReleaseStatus } from "./release.js";

const mb = (bytes: number) => `${(bytes / 1_048_576).toFixed(1)} MB`;

function Hash({ label, value }: { label: string; value: string }) {
  const [copied, setCopied] = useState<"done" | "failed" | null>(null);
  const [full, setFull] = useState(false);
  return (
    <div className="verify-row">
      <dt>{label}</dt>
      <dd>
        {/* The whole fingerprint is one click away and selectable, so a blocked clipboard is never a dead end. */}
        <code
          className="download-hash"
          title={value}
          onClick={() => setFull(true)}
        >
          {full ? value : `${value.slice(0, 10)}…${value.slice(-8)}`}
        </code>
        <button
          type="button"
          className="secondary"
          aria-label={`Copy ${label} fingerprint`}
          onClick={() => {
            const done = (result: "done" | "failed") => {
              setCopied(result);
              if (result === "failed") setFull(true);
              window.setTimeout(() => setCopied(null), 2400);
            };
            if (!navigator.clipboard) {
              done("failed");
              return;
            }
            void navigator.clipboard
              .writeText(value)
              .then(() => done("done"))
              .catch(() => done("failed"));
          }}
        >
          {copied === "done" ? "Copied" : "Copy"}
        </button>
        {copied === "failed" && (
          <small role="status">Couldn’t copy. Select it to copy.</small>
        )}
      </dd>
    </div>
  );
}

function Steps({ children }: { children: ReactNode[] }) {
  return (
    <ol className="dl-steps">
      {children.map((step, index) => (
        <li key={index}>{step}</li>
      ))}
    </ol>
  );
}

export function DownloadsPage() {
  const [install, askToInstall] = useInstall();
  const { release, failed, retry } = useReleaseStatus();
  const windows = release?.installer ?? release;
  const android = release?.android;
  const linux = release?.linux;
  const pending = release === undefined;
  return (
    <section className="public-section downloads-page">
      <div className="downloads-heading">
        <div>
          <h1>Downloads</h1>
          <p>
            Install on the device you want to reach. Connect from any browser.
          </p>
        </div>
      </div>
      {failed && (
        <p className="error" role="alert">
          Couldn’t load downloads.{" "}
          <button className="secondary" onClick={retry}>
            Try again
          </button>
        </p>
      )}
      <div className="download-platforms" aria-busy={pending}>
        <article className="download-platform">
          <svg
            className="download-platform-icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            aria-hidden="true"
          >
            <rect x="3" y="4" width="18" height="13" rx="2" />
            <path d="M8 21h8m-4-4v4" />
          </svg>
          <h2>Windows</h2>
          <p className="download-platform-meta">
            x64{windows && <> · {mb(windows.bytes)}</>}
          </p>
          {windows ? (
            <a className="button" href={`/downloads/${windows.file}`} download>
              Download for Windows
            </a>
          ) : (
            <button disabled>
              {pending ? "Checking…" : failed ? "Not loaded" : "Unavailable"}
            </button>
          )}
          {release && windows && (
            <>
              <Steps>
                {[
                  release.installer
                    ? "Run the installer."
                    : "Extract the ZIP and run Install.ps1.",
                  "Your browser opens: sign in and add the computer.",
                  "Choose if you can connect when nobody is there.",
                ]}
              </Steps>
              {/* Fingerprints and trust files are for people who check them; the steps above are the default path. */}
              <details className="verify-details">
                <summary className="verify-title">Verify this download</summary>
                <dl className="verify">
                  <Hash label="Installer" value={windows.sha256} />
                  {release.installer && (
                    <Hash label="ZIP" value={release.sha256} />
                  )}
                  {release.signing && (
                    <Hash label="Publisher" value={release.signing.sha256} />
                  )}
                </dl>
                <p className="verify-links">
                  {release.installer && (
                    <a href={`/downloads/${release.file}`} download>
                      ZIP package
                    </a>
                  )}
                  {release.signing && (
                    <>
                      <a
                        href={`/downloads/${release.signing.certificate}`}
                        download
                      >
                        Certificate
                      </a>
                      <span>
                        Expires{" "}
                        <time dateTime={release.signing.notAfter}>
                          {new Date(release.signing.notAfter)
                            .toISOString()
                            .slice(0, 10)}
                        </time>
                      </span>
                    </>
                  )}
                </p>
              </details>
              {release.signing && (
                <p className="download-trust">
                  Windows may warn about an unknown publisher the first time.
                </p>
              )}
            </>
          )}
        </article>
        <article className="download-platform">
          <svg
            className="download-platform-icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            aria-hidden="true"
          >
            <rect x="6" y="2" width="12" height="20" rx="2" />
            <path d="M10 18h4" />
          </svg>
          <h2>Android</h2>
          <p className="download-platform-meta">
            Android 8+{android && <> · {mb(android.bytes)}</>}
          </p>
          {android ? (
            <a className="button" href={`/downloads/${android.file}`} download>
              Download for Android
            </a>
          ) : (
            <button disabled>
              {pending ? "Checking…" : failed ? "Not loaded" : "Unavailable"}
            </button>
          )}
          {android && (
            <>
              <Steps>
                {[
                  "Install the APK.",
                  "Allow only what you want to share.",
                  "Control needs accessibility access in Android Settings.",
                ]}
              </Steps>
              <details className="verify-details">
                <summary className="verify-title">Verify this download</summary>
                <dl className="verify">
                  <Hash label="APK" value={android.sha256} />
                  {android.signer && (
                    <Hash label="Signing key" value={android.signer} />
                  )}
                </dl>
              </details>
            </>
          )}
        </article>
        <article className="download-platform">
          <svg
            className="download-platform-icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            aria-hidden="true"
          >
            <rect x="3" y="4" width="18" height="16" rx="2" />
            <path d="m7 9 3 3-3 3m6 0h4" />
          </svg>
          <h2>Linux</h2>
          <p className="download-platform-meta">
            Ubuntu 22.04+, Debian 12+{linux && <> · {mb(linux.bytes)}</>}
          </p>
          {linux ? (
            <a className="button" href={`/downloads/${linux.file}`} download>
              Download for Linux
            </a>
          ) : (
            <button disabled>
              {pending ? "Checking…" : failed ? "Not loaded" : "Unavailable"}
            </button>
          )}
          {linux && (
            <>
              <Steps>
                {[
                  <span>
                    Install it: <code>sudo apt install ./{linux.file}</code>
                  </span>,
                  "Open Beacon Remote and add the computer.",
                  "At sign-in, choose an X11 or Xorg desktop. Wayland isn’t supported yet.",
                ]}
              </Steps>
              <details className="verify-details">
                <summary className="verify-title">Verify this download</summary>
                <dl className="verify">
                  <Hash label="Package" value={linux.sha256} />
                </dl>
              </details>
            </>
          )}
        </article>
      </div>
      {install && (
        <section className="install-site" aria-label="Install this site">
          <div>
            <h2>This site as an app</h2>
            <p>
              {install === "ask"
                ? "Your devices, one tap away."
                : "In Safari, tap Share, then Add to Home Screen."}
            </p>
          </div>
          {install === "ask" && (
            <button type="button" onClick={() => void askToInstall()}>
              Install
            </button>
          )}
        </section>
      )}
      <p className="downloads-release" role="status">
        {pending ? (
          "Checking for the current release…"
        ) : release ? (
          <>
            {release.version} ·{" "}
            <time dateTime={release.publishedAt}>
              {new Date(release.publishedAt).toISOString().slice(0, 10)}
            </time>
          </>
        ) : failed ? null : (
          "No release is published right now."
        )}
      </p>
    </section>
  );
}
