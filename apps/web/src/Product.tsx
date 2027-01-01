import { deviceFromHash } from "./device-shortcut.js";
import { openContact } from "./Contact.js";
import { GuestSupport } from "./GuestSupport.js";
import { Badge, Character, Spark } from "./Characters.js";
import { DownloadsPage } from "./DownloadsPage.js";
export { useRelease } from "./release.js";

export type Page =
  | "home"
  | "signin"
  | "computers"
  | "downloads"
  | "support"
  | "security"
  | "sessions"
  | "assist"
  | "activity"
  | "settings"
  | "notice";

/** The change that "This wasn't me" in an email is about. */
export const noticeFromHash = () =>
  /^#notice=([0-9a-f-]{36})$/.exec(window.location.hash)?.[1] ?? null;

/** The Windows prompt a phone's alert is about (ADR 0103). */
export const promptFromHash = () =>
  /^#answer=([0-9a-f-]{36})$/.exec(window.location.hash)?.[1] ?? null;

export function pageFromHash(): Page {
  const raw = window.location.hash.slice(1);
  // A desktop shortcut to one device opens on the device list.
  if (promptFromHash() || deviceFromHash(window.location.hash))
    return "computers";
  if (noticeFromHash()) return "notice";
  // Sign-up and password-reset are views of the sign-in card.
  const page = raw === "signup" || raw === "forgot" ? "signin" : raw;
  return [
    "signin",
    "computers",
    "downloads",
    "support",
    "security",
    "sessions",
    "assist",
    "activity",
    "settings",
  ].includes(page)
    ? (page as Page)
    : "home";
}

export function Brand() {
  return (
    <a className="brand" href="#home" aria-label="Beacon Remote home">
      <svg
        className="brand-mark"
        viewBox="0 0 48 48"
        aria-hidden="true"
        focusable="false"
      >
        <rect width="48" height="48" rx="13" fill="#2D6CF6" />
        <rect x="6" y="15" width="27" height="19" rx="5.5" fill="#fff" />
        <rect x="9" y="18" width="21" height="13" rx="3" fill="#2D6CF6" />
        <circle cx="15.5" cy="23.2" r="1.8" fill="#fff" />
        <circle cx="23.5" cy="23.2" r="1.8" fill="#fff" />
        <path
          d="M16 27 q4 3.2 8 0"
          fill="none"
          stroke="#fff"
          strokeWidth="1.8"
          strokeLinecap="round"
        />
        <rect x="17" y="34" width="6" height="3.5" fill="#fff" />
        <rect x="12" y="37" width="16" height="3.5" rx="1.75" fill="#fff" />
        <g className="brand-arcs" fill="none" stroke="#73E4CD">
          <circle cx="36.5" cy="12.5" r="2.5" fill="#73E4CD" stroke="none" />
          <path
            d="M36.5 6.5 a6 6 0 0 1 6 6"
            strokeWidth="2.8"
            strokeLinecap="round"
          />
          <path
            d="M36.5 1.5 a11 11 0 0 1 11 11"
            strokeWidth="2.8"
            strokeLinecap="round"
          />
        </g>
      </svg>
      <span>
        Beacon <small>Remote</small>
      </span>
    </a>
  );
}

export function ProductPage({
  page,
  signedIn,
}: {
  page: Page;
  signedIn: boolean;
}) {
  const workspace = signedIn ? "#computers" : "#signin";
  if (page === "home")
    return (
      <>
        <section className="hero">
          <div className="hero-art hero-art-left" aria-hidden="true">
            <Character tone="blue" mood="wave" className="hero-char big" />
            <Character tone="mint" mood="awake" className="hero-char small" />
            <Spark className="p1" />
            <Spark className="p2" />
            <Badge kind="lock" className="p3" />
          </div>
          <div className="hero-copy">
            <h1>
              Remote access that{" "}
              <span className="scribbled">
                knocks first.
                <svg viewBox="0 0 340 22" aria-hidden="true" focusable="false">
                  <path d="M3 14 C 52 4, 118 18, 176 9 S 292 12, 337 5" />
                </svg>
              </span>
            </h1>
            <p className="hero-lede">
              Open your computer or Android phone from any browser.
            </p>
            <div className="actions">
              <a className="button" href={workspace}>
                {signedIn ? "Open my devices" : "Sign in"}
              </a>
              <a className="button soft" href="#downloads">
                Download
              </a>
            </div>
          </div>
          <div className="hero-art hero-art-right" aria-hidden="true">
            <Character tone="sun" mood="awake" className="hero-char big" />
            <Character tone="coral" mood="asleep" className="hero-char small" />
            <Badge kind="check" className="p3" />
            <Spark className="p1" />
            <Spark className="p2" />
          </div>
        </section>

        <section className="section reveal">
          <h2 className="section-title">You stay in charge.</h2>
          <div className="bento">
            <article className="tile tile-ask">
              <div className="tile-ui">
                <div className="shot-dialog" aria-hidden="true">
                  <div className="shot-dialog-title">
                    <img src="/beacon-mark.svg" alt="" />
                    Beacon Remote
                  </div>
                  <p className="shot-dialog-ask">
                    Allow a browser to view this computer?
                  </p>
                  <p>It can see your screen, not control it.</p>
                  <div className="shot-dialog-actions">
                    <span>Decline</span>
                    <span className="is-primary">Allow once</span>
                  </div>
                </div>
              </div>
              <h3>It asks first.</h3>
              <p>
                Every connection asks first, unless you let your own account in.
              </p>
            </article>
            <article className="tile tile-visible">
              <div className="tile-ui" aria-hidden="true">
                <div className="banner">
                  <span className="banner-dot" />
                  <span>A browser is viewing this computer</span>
                  <span className="banner-stop">Stop</span>
                </div>
              </div>
              <h3>You can always see it.</h3>
              <p>Sharing always shows, with a Stop button.</p>
            </article>
            <article className="tile tile-input">
              <div className="tile-ui" aria-hidden="true">
                <div className="segmented">
                  <span className="is-on">View only</span>
                  <span>Control</span>
                </div>
              </div>
              <h3>Viewing is not control.</h3>
              <p>Watching and control are separate.</p>
            </article>
            <article className="tile tile-revoke">
              <div className="tile-ui" aria-hidden="true">
                <div className="mini-row">
                  <Character tone="coral" mood="locked" className="mini-char" />
                  <span>
                    <strong>LAB-NODE-03</strong>
                    <small>Removed</small>
                  </span>
                </div>
              </div>
              <h3>Remove it and it stays out.</h3>
              <p>Its access ends at once.</p>
            </article>
          </div>
        </section>

        <section className="section reveal">
          <h2 className="section-title">Set up in three steps.</h2>
          <ol className="path">
            <li>
              <Character tone="sun" mood="awake" className="path-char" />
              <h3>Install the app</h3>
              <p>On the PC or phone you want to reach.</p>
            </li>
            <li>
              <Character tone="mint" mood="wave" className="path-char" />
              <h3>Add it to your account</h3>
              <p>Sign in and confirm the device.</p>
            </li>
            <li>
              <Character tone="blue" mood="awake" className="path-char" />
              <h3>Connect</h3>
              <p>Pick a device and connect.</p>
            </li>
          </ol>
        </section>

        <section className="cta-block reveal">
          <div className="cta-copy">
            <h2>Ready when your devices are.</h2>
            <a className="button light" href="#downloads">
              Download
            </a>
          </div>
          <div className="cta-art" aria-hidden="true">
            <Character tone="mint" mood="wave" className="cta-char" />
            <Character tone="sun" mood="awake" className="cta-char two" />
          </div>
        </section>
      </>
    );
  if (page === "downloads") return <DownloadsPage />;
  if (page === "support" || page === "assist")
    return (
      <section className="public-section">
        <div className="page-head">
          <h1>Support</h1>
          <Character tone="sun" mood="wave" className="page-char" />
        </div>
        <div className="support-columns">
          <div>
            <h2>Getting help</h2>
            <p>Got a link? Open it. Otherwise:</p>
            <ol className="help-steps">
              <li>In Beacon Remote on your computer, choose Support code.</li>
              <li>Read the code to the person helping you.</li>
              <li>Choose Allow. Stop any time.</li>
            </ol>
          </div>
          <div>
            <h2>Helping someone</h2>
            <p>Enter the code they read to you. No account needed.</p>
            <GuestSupport />
          </div>
          <div>
            <h2>Contact us</h2>
            <p>A question, a problem or an idea.</p>
            <button type="button" className="secondary" onClick={openContact}>
              Write to us
            </button>
          </div>
        </div>
      </section>
    );
  if (page === "security")
    return (
      <section className="public-section">
        <div className="page-head">
          <h1>Security</h1>
          <Character tone="blue" mood="awake" className="page-char" />
        </div>
        <p className="page-lede">Nothing connects unless you allow it.</p>
        <div className="security-grid">
          <article className="tile mint">
            <h2>Asks first</h2>
            <p>
              Every connection needs approval, unless you let your own account
              in.
            </p>
          </article>
          <article className="tile sun">
            <h2>Always stoppable</h2>
            <p>A Stop button stays on screen while you share.</p>
          </article>
          <article className="tile blue">
            <h2>Keys stay put</h2>
            <p>Each device keeps its own key. Codes work once.</p>
          </article>
          <article className="tile coral">
            <h2>View means view</h2>
            <p>Watching never grants mouse or keyboard.</p>
          </article>
        </div>
        <p className="security-note">
          Build and signing details are on the{" "}
          <a href="#downloads">Downloads</a> page.
        </p>
      </section>
    );
  return null;
}
