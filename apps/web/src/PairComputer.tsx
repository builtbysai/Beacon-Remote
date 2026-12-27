import { useEffect, useRef, useState } from "react";
import { Character } from "./Characters.js";
import { api, ApiError } from "./api.js";
import { Dialog } from "./Dialog.js";
import { useReleaseStatus } from "./release.js";
import { qrModules } from "./qr.js";

type Progress = {
  state: "waiting" | "claimed" | "expired" | "cancelled" | "unavailable";
  machine: { id: string; name: string } | null;
};
type Invitation = { code: string; deadline: number };

// Opens the Android app with the code filled in; the person still taps Pair there.
/** The pairing link drawn as a QR code (an SVG of dark squares). A phone's camera opens it in the Beacon app. */
export function PairingQr({ link }: { link: string }) {
  const modules = qrModules(link);
  if (!modules) return null;
  const quiet = 4;
  const size = modules.length + quiet * 2;
  const path = modules
    .flatMap((row, y) =>
      row.map((dark, x) => (dark ? `M${x + quiet} ${y + quiet}h1v1h-1z` : "")),
    )
    .join("");
  return (
    <svg
      className="pairing-qr"
      viewBox={`0 0 ${size} ${size}`}
      role="img"
      aria-label="QR code for the phone pairing link"
      shapeRendering="crispEdges"
    >
      <rect width={size} height={size} fill="#fff" />
      <path d={path} fill="#171a19" />
    </svg>
  );
}

export function pairingLink(origin: string, code: string) {
  return `beaconremote://pair?code=${encodeURIComponent(code)}&server=${encodeURIComponent(origin)}`;
}

// The other way round: the device shows a short code, and the person types it here and approves it.
function DeviceCodeApproval({
  onApproved,
}: {
  onApproved: (id: string, name: string) => void;
}) {
  const [text, setText] = useState("");
  const [found, setFound] = useState<{ name: string } | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const compact = text.replace(/[^A-Za-z0-9]/g, "").toUpperCase();

  async function check() {
    setBusy(true);
    setMessage("");
    setFound(null);
    try {
      setFound(
        await api<{ name: string }>("device-pairing/lookup", {
          userCode: compact,
        }),
      );
    } catch {
      setMessage(
        "That code was not found. Check it on the device; codes last ten minutes.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function approve() {
    setBusy(true);
    setMessage("");
    try {
      const result = await api<{ machineId: string; name: string }>(
        "device-pairing/approve",
        { userCode: compact },
      );
      onApproved(result.machineId, result.name);
    } catch {
      setMessage("Could not approve it. Ask the device for a new code.");
      setFound(null);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="pairing-device-code">
      <p>Type the code it shows.</p>
      <div className="pairing-code-row">
        <input
          aria-label="Code shown on the device"
          placeholder="XXXX-XXXX"
          autoFocus
          value={text}
          maxLength={9}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            setText(event.target.value);
            setFound(null);
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter" && compact.length === 8 && !busy)
              void check();
          }}
        />
        <button
          disabled={compact.length !== 8 || busy}
          onClick={() => void check()}
        >
          Continue
        </button>
      </div>
      {found && (
        <div role="status">
          <p>Is {found.name} the device in front of you?</p>
          <button disabled={busy} onClick={() => void approve()}>
            Add {found.name}
          </button>
        </div>
      )}
      {message && (
        <p className="error" role="alert">
          {message}
        </p>
      )}
    </div>
  );
}

type Way = "windows" | "android" | "code";
const agent = () =>
  typeof navigator === "undefined" ? "" : navigator.userAgent;

export function PairComputer({
  onClose,
  onPaired,
}: {
  onClose: () => void;
  onPaired: (id: string | null) => void;
}) {
  const [invitation, setInvitation] = useState<Invitation | null>(null);
  const [progress, setProgress] = useState<Progress>({
    state: "waiting",
    machine: null,
  });
  const [error, setError] = useState("");
  const [statusError, setStatusError] = useState("");
  const [creating, setCreating] = useState(true);
  const [copied, setCopied] = useState<"code" | "address" | null>(null);
  const onAndroid = /Android/.test(agent());
  const onWindows = /Windows/.test(agent());
  // Starts with the device in the person's hands.
  const [way, setWay] = useState<Way>(onAndroid ? "android" : "windows");
  const { release } = useReleaseStatus();
  const installer = release?.installer ?? release;
  const [seconds, setSeconds] = useState(300);
  // The code's full lifetime as the server issued it, so the bar starts full whatever that lifetime is.
  const [lifetime, setLifetime] = useState(300);
  const [attempt, setAttempt] = useState(0);
  const owned = useRef<string | null>(null);
  const settled = useRef(false);
  const paired = useRef(onPaired);
  paired.current = onPaired;
  useEffect(() => {
    let live = true;
    settled.current = false;
    setCreating(true);
    setError("");
    setStatusError("");
    setCopied(null);
    setInvitation(null);
    setProgress({ state: "waiting", machine: null });
    // Do not abort issuance and lose the returned bearer. If the panel closes
    // while issuance is pending, cancel only the code this request created.
    void api<{ code: string; expiresInSeconds: number }>(
      "enrollments",
      {},
      AbortSignal.timeout(10_000),
    )
      .then((result) => {
        if (!live) {
          void api(
            "enrollments/cancel",
            { code: result.code },
            AbortSignal.timeout(5000),
          ).catch(() => {});
          return;
        }
        owned.current = result.code;
        setInvitation({
          code: result.code,
          deadline: performance.now() + result.expiresInSeconds * 1000,
        });
        setSeconds(result.expiresInSeconds);
        setLifetime(Math.max(1, result.expiresInSeconds));
      })
      .catch(() => {
        if (live) setError("Couldn’t create a pairing code. Try again.");
      })
      .finally(() => {
        if (live) setCreating(false);
      });
    return () => {
      live = false;
      const code = owned.current;
      owned.current = null;
      if (code)
        void api<Progress>(
          "enrollments/cancel",
          { code },
          AbortSignal.timeout(5000),
        )
          // The computer was quicker: it is in the account, so show it.
          .then((result) => {
            if (result.state === "claimed")
              paired.current(result.machine?.id ?? null);
          })
          .catch(() => {});
    };
  }, [attempt]);

  useEffect(() => {
    if (!invitation || progress.state !== "waiting") return;
    const timer = window.setInterval(
      () =>
        setSeconds(
          Math.max(
            0,
            Math.ceil((invitation.deadline - performance.now()) / 1000),
          ),
        ),
      1000,
    );
    return () => window.clearInterval(timer);
  }, [invitation, progress.state]);

  useEffect(() => {
    if (!invitation) return;
    const controller = new AbortController();
    let timer: number | undefined;
    async function poll() {
      if (controller.signal.aborted || settled.current) return;
      try {
        const result = await api<Progress>(
          "enrollments/status",
          { code: invitation!.code },
          AbortSignal.any([controller.signal, AbortSignal.timeout(5000)]),
        );
        if (controller.signal.aborted || settled.current) return;
        setProgress(result);
        setStatusError("");
        if (result.state !== "waiting") {
          setError("");
          settled.current = true;
          owned.current = null;
          if (result.state === "claimed")
            paired.current(result.machine?.id ?? null);
          return;
        }
      } catch (failure) {
        if (controller.signal.aborted || settled.current) return;
        if (failure instanceof ApiError && failure.status === 404) {
          settled.current = true;
          owned.current = null;
          setProgress({ state: "unavailable", machine: null });
          setStatusError("");
          return;
        }
        setStatusError("Couldn’t check pairing. Trying again.");
      }
      timer = window.setTimeout(() => void poll(), 2000);
    }
    void poll();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [invitation]);

  async function copy(value: string, kind: "code" | "address") {
    const code = owned.current;
    try {
      await navigator.clipboard.writeText(value);
      if (owned.current === code && !settled.current) {
        setCopied(kind);
        setError("");
      }
    } catch {
      if (owned.current === code && !settled.current)
        setError("Couldn’t copy. Select it instead.");
    }
  }
  const added = (id: string, name: string) => {
    // The device was approved directly, so the one-use code is no longer needed.
    if (invitation)
      void api(
        "enrollments/cancel",
        { code: invitation.code },
        AbortSignal.timeout(5000),
      ).catch(() => undefined);
    owned.current = null;
    settled.current = true;
    setProgress({ state: "claimed", machine: { id, name } });
    paired.current(id);
  };
  const claimed = progress.state === "claimed";
  const ended =
    progress.state === "expired" ||
    progress.state === "cancelled" ||
    progress.state === "unavailable";
  const again = () => setAttempt((value) => value + 1);
  const address = window.location.host;
  const code = invitation && (
    <div className="pairing-code">
      <button
        type="button"
        className="pairing-code-copy"
        disabled={seconds <= 0}
        onClick={() => void copy(invitation.code, "code")}
      >
        <code aria-label="Pairing code">
          {seconds > 0 ? invitation.code : "Checking…"}
        </code>
        <span aria-live="polite">{copied === "code" ? "Copied" : "Copy"}</span>
      </button>
      <div
        className="pairing-timer"
        role="timer"
        aria-label={`Expires in ${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`}
        style={{
          ["--left" as string]: `${Math.max(0, Math.min(1, seconds / lifetime)) * 100}%`,
        }}
      >
        <i />
      </div>
    </div>
  );
  return (
    <Dialog
      className="pairing-panel"
      titleId="pairing-title"
      title={claimed ? "It’s paired" : "Add a computer"}
      aria-busy={creating}
      onClose={onClose}
    >
      {(error || statusError) && (
        <p className="error" role="alert">
          {error || statusError}
        </p>
      )}
      {claimed ? (
        <div role="status" className="pairing-done">
          <Character tone="mint" mood="wow" className="pairing-done-char" />
          <p>
            <strong>{progress.machine?.name ?? "Your device"}</strong> is in
            your list. Choose on the device what it shares.
          </p>
        </div>
      ) : (
        <>
          <div
            className="segmented pairing-ways"
            role="group"
            aria-label="What are you adding?"
          >
            {(
              [
                ["windows", "Windows PC"],
                ["android", "Android phone"],
              ] as const
            ).map(([value, label]) => (
              <button
                key={value}
                type="button"
                aria-pressed={way === value}
                onClick={() => setWay(value)}
              >
                {label}
              </button>
            ))}
          </div>
          <div className="pairing-way" key={way}>
            {way === "code" ? (
              <DeviceCodeApproval onApproved={added} />
            ) : ended ? (
              <div className="pairing-ended">
                <p role="status">
                  {progress.state === "expired"
                    ? "This code expired."
                    : "This code is no longer available."}
                </p>
                <button className="pairing-again" onClick={again}>
                  Get a new code
                </button>
              </div>
            ) : way === "windows" ? (
              <>
                {onWindows ? (
                  <>
                    <p>
                      Install it on this PC. It comes back here to be added.
                    </p>
                    {installer && (
                      <a
                        className="button pairing-main"
                        href={`/downloads/${installer.file}`}
                        download
                      >
                        Download for Windows
                      </a>
                    )}
                  </>
                ) : (
                  <>
                    <p>
                      On the PC, open this address and choose Download. The PC
                      then asks to be added.
                    </p>
                    <button
                      type="button"
                      className="pairing-code-copy pairing-address"
                      onClick={() =>
                        void copy(window.location.origin, "address")
                      }
                    >
                      <strong>{address}</strong>
                      <span aria-live="polite">
                        {copied === "address" ? "Copied" : "Copy"}
                      </span>
                    </button>
                  </>
                )}
                <p className="pairing-or">Already installed? Use this code.</p>
                {code}
              </>
            ) : onAndroid ? (
              <>
                <p>Install the app on this phone, then open it from here.</p>
                {invitation && seconds > 0 && (
                  <a
                    className="button pairing-main"
                    href={pairingLink(window.location.origin, invitation.code)}
                  >
                    Open in the app
                  </a>
                )}
                {release?.android && (
                  <a
                    className="button secondary pairing-main"
                    href={`/downloads/${release.android.file}`}
                    download
                  >
                    Get the app
                  </a>
                )}
              </>
            ) : (
              <>
                <p>
                  Install the app from <strong>{address}</strong> on the phone,
                  then scan this with its camera.
                </p>
                {invitation && seconds > 0 && (
                  <PairingQr
                    link={pairingLink(window.location.origin, invitation.code)}
                  />
                )}
              </>
            )}
            {!creating && !invitation && !ended && way !== "code" && (
              <button className="pairing-again" onClick={again}>
                Try again
              </button>
            )}
          </div>
          <button
            type="button"
            className="link-button"
            onClick={() =>
              setWay(
                way !== "code" ? "code" : onAndroid ? "android" : "windows",
              )
            }
          >
            {way === "code" ? "Back" : "The device shows a code instead"}
          </button>
        </>
      )}
    </Dialog>
  );
}
