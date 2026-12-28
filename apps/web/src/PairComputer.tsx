import { useEffect, useRef, useState } from "react";
import { Character } from "./Characters.js";
import { api, ApiError } from "./api.js";
import { Dialog } from "./Dialog.js";
import { addAddress } from "./AddDevice.js";
import { qrModules } from "./qr.js";

type Progress = {
  state: "waiting" | "claimed" | "expired" | "cancelled" | "unavailable";
  machine: { id: string; name: string } | null;
};
type Invitation = { code: string; deadline: number };

/** The address drawn as a QR code (an SVG of dark squares), for any phone's camera. */
export function PairingQr({
  link,
  label = "QR code of the address",
}: {
  link: string;
  label?: string;
}) {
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
      aria-label={label}
      shapeRendering="crispEdges"
    >
      <rect width={size} height={size} fill="#fff" />
      <path d={path} fill="#171a19" />
    </svg>
  );
}

/** Opens the installed app with the code filled in; the person still confirms there. */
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
      setMessage("Code not found. Check it on the device.");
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
      <label htmlFor="device-code">Or type the code the device shows</label>
      <div className="pairing-code-row">
        <input
          id="device-code"
          placeholder="XXXX-XXXX"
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

          className="secondary"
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

const agent = () =>
  typeof navigator === "undefined" ? "" : navigator.userAgent;

export function PairComputer({
  onClose,
  onPaired,
}: {
  onClose: () => void;
  onPaired: (id: string | null) => void;
}) {
  const [showQr, setShowQr] = useState(false);
  const [invitation, setInvitation] = useState<Invitation | null>(null);
  const [progress, setProgress] = useState<Progress>({
    state: "waiting",
    machine: null,
  });
  const [error, setError] = useState("");
  const [statusError, setStatusError] = useState("");
  const [creating, setCreating] = useState(true);
  const [copied, setCopied] = useState(false);
  const onAndroid = /Android/.test(agent());
  const onWindows = /Windows/.test(agent());
  const [seconds, setSeconds] = useState(900);
  // The code's full lifetime as the server issued it, so the bar starts full whatever that lifetime is.
  const [lifetime, setLifetime] = useState(900);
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
    setCopied(false);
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

  async function copy(value: string) {
    const code = owned.current;
    try {
      await navigator.clipboard.writeText(value);
      if (owned.current === code && !settled.current) {
        setCopied(true);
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
  const usable = invitation && seconds > 0;
  const address = invitation
    ? addAddress(window.location.host, invitation.code)
    : "";
  const link = `${window.location.protocol}//${address}`;
  const thisDevice = onAndroid ? "phone" : onWindows ? "PC" : "";
  return (
    <Dialog
      className="pairing-panel"
      titleId="pairing-title"
      title={claimed ? "It’s paired" : "Add a device"}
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
            your list.
          </p>
        </div>
      ) : (
        <>
          {ended ? (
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
          ) : (
            <div className="pairing-way">
              <p>Open this address on the device you want to add.</p>
              {invitation && (
                <div className="pairing-code">
                  <button
                    type="button"
                    className="pairing-code-copy"
                    disabled={!usable}
                    onClick={() => void copy(link)}
                  >
                    <code aria-label="Address for the new device">
                      {usable ? (
                        <>
                          {address.slice(0, -invitation.code.length)}
                          <strong>{invitation.code}</strong>
                        </>
                      ) : (
                        "Checking…"
                      )}
                    </code>
                    <span aria-live="polite">{copied ? "Copied" : "Copy"}</span>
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
              )}
              {usable && (
                <div className="pairing-more">
                  <button
                    type="button"
                    className="secondary"
                    aria-expanded={showQr}
                    onClick={() => setShowQr(!showQr)}
                  >
                    {showQr ? "Hide QR code" : "Show QR code"}
                  </button>
                  {thisDevice && (
                    <a
                      className="button secondary"
                      href={`/add#${invitation.code}`}
                    >
                      Add this {thisDevice}
                    </a>
                  )}
                </div>
              )}
              {usable && showQr && <PairingQr link={link} />}
              {!creating && !invitation && (
                <button className="pairing-again" onClick={again}>
                  Try again
                </button>
              )}
            </div>
          )}
          <DeviceCodeApproval onApproved={added} />
        </>
      )}
    </Dialog>
  );
}
