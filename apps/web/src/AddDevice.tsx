import { Character } from "./Characters.js";
import { pairingLink } from "./PairComputer.js";
import { useReleaseStatus } from "./release.js";

/** The code in the address a new device opens (/add#AB3K-9PQ2), or null. Only the fragment holds it, so no server or
 * log sees it. */
export function addCode(pathname: string, hash: string): string | null {
  if (!isAddPage(pathname)) return null;
  const code = hash.replace(/^#/, "").replace(/[^A-Za-z0-9]/g, "");
  return /^[A-Za-z0-9]{8}$/.test(code)
    ? `${code.slice(0, 4)}-${code.slice(4)}`.toUpperCase()
    : null;
}
export const isAddPage = (pathname: string) => /^\/add\/?$/.test(pathname);
/** What to type on the device: the site's name, then the code. */
export const addAddress = (host: string, code: string) => `${host}/add#${code}`;

/** The installer reads the code from its own name and asks once: install and join (ADR 0107). */
export const setupName = (code: string) => `BeaconRemoteSetup-${code}.exe`;

/** Opened on the device being added: install, then hand the code to the app, which asks before it joins. */
export function AddDevice() {
  const code = addCode(window.location.pathname, window.location.hash);
  const agent = navigator.userAgent;
  const android = /Android/.test(agent);
  const windows = /Windows/.test(agent);
  const linux = !android && /Linux/.test(agent);
  const { release } = useReleaseStatus();
  const file = android
    ? release?.android?.file
    : linux
      ? release?.linux?.file
      : (release?.installer ?? release)?.file;
  return (
    <main className="add-device">
      <Character
        tone={code ? "blue" : "coral"}
        mood={code ? "wave" : "asleep"}
        className="add-device-char"
      />
      <h1>
        {!code
          ? "This address has no code"
          : android
            ? "Add this phone"
            : windows
              ? "Add this PC"
              : linux
                ? "Add this computer"
                : "Open this on the device to add"}
      </h1>
      {!code ? (
        <>
          <p>Choose Add a device in your account to get a new one.</p>
          <a className="button" href="/#computers">
            Open Beacon Remote
          </a>
        </>
      ) : !android && !windows && !linux ? (
        <p>It works on Windows and Linux computers and Android phones.</p>
      ) : windows ? (
        <>
          {file && (
            <a
              className="button"
              href={`/downloads/${file}`}
              download={setupName(code)}
            >
              Download
            </a>
          )}
          <p>Open the file. It installs Beacon Remote and adds this PC.</p>
          <p>
            Already installed?{" "}
            <a href={pairingLink(window.location.origin, code)}>Add this PC</a>
          </p>
          <p className="fine">
            It joins the account that made the code <code>{code}</code>. Not
            yours? Close this page.
          </p>
        </>
      ) : (
        <>
          <ol>
            <li>
              <span>{linux ? "Get the app" : "Install the app"}</span>
              {file && (
                <a
                  className="button secondary"
                  href={`/downloads/${file}`}
                  download
                >
                  Download
                </a>
              )}
            </li>
            {linux && file && (
              <li>
                <span>
                  In the folder with the download, run{" "}
                  <code>sudo apt install ./{file}</code>
                </span>
              </li>
            )}
            <li>
              <span>Then add it</span>
              <a
                className="button"
                href={pairingLink(window.location.origin, code)}
              >
                {linux ? "Add this computer" : "Add this phone"}
              </a>
            </li>
          </ol>
          <p className="fine">
            It joins the account that made the code <code>{code}</code>. Not
            yours? Close this page.
          </p>
        </>
      )}
    </main>
  );
}
