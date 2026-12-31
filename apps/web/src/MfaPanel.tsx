import { useEffect, useState, type FormEvent } from "react";
import { api, ApiError } from "./api.js";
import { PairingQr } from "./PairComputer.js";
import { useProof } from "./Proof.js";

type State = { available: boolean; enabled: boolean };

// Two-step sign-in with an authenticator app (ADR 0025). The QR code is drawn here, so the key
// goes nowhere else; it can also be typed.
export function MfaPanel() {
  const [state, setState] = useState<State | null>(null);
  const [secret, setSecret] = useState<{ key: string; url: string } | null>(
    null,
  );
  const [codes, setCodes] = useState<string[] | null>(null);
  const [turningOff, setTurningOff] = useState(false);
  const proof = useProof(turningOff);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function load() {
    try {
      setState(await api<State>("mfa"));
    } catch {
      setError("Could not load two-step sign-in.");
    }
  }
  useEffect(() => {
    void load();
  }, []);

  async function begin() {
    setBusy(true);
    setError("");
    try {
      const result = await api<{ secret: string; otpauthUrl: string }>(
        "mfa/setup",
        {},
      );
      setSecret({ key: result.secret, url: result.otpauthUrl });
    } catch (caught) {
      setError(
        caught instanceof ApiError && caught.status === 403
          ? "Sign out and in again first, then try again."
          : "Could not start setup.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function enable(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const code = String(new FormData(event.currentTarget).get("code") ?? "");
    setBusy(true);
    setError("");
    try {
      const result = await api<{ recoveryCodes: string[] }>("mfa/enable", {
        code,
      });
      setCodes(result.recoveryCodes);
      setSecret(null);
      await load();
    } catch (caught) {
      setError(
        caught instanceof ApiError && caught.status === 403
          ? "Sign out and in again first, then try again."
          : "That code did not work. Try again.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function disable(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError("");
    try {
      await api("mfa/disable", {
        password: form.get("password") || undefined,
        code: form.get("code"),
      });
      await load();
    } catch {
      setError("Password or code did not work.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="quiet-panel mfa-panel">
      <h2>Two-step sign-in</h2>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {!state ? (
        <p role="status">Loading…</p>
      ) : !state.available ? (
        <p>Two-step sign-in is not available on this server.</p>
      ) : codes ? (
        <>
          <p>
            Save these recovery codes. Each works once, and they won’t be shown
            again.
          </p>
          <pre className="recovery-codes">{codes.join("\n")}</pre>
          <button onClick={() => setCodes(null)}>I saved them</button>
        </>
      ) : state.enabled && !turningOff ? (
        <>
          <p>On. Your authenticator app gives the code.</p>
          <button className="secondary" onClick={() => setTurningOff(true)}>
            Turn off…
          </button>
        </>
      ) : state.enabled ? (
        <form onSubmit={disable} className="mfa-form">
          {proof?.password !== false && (
            <label>
              Current password
              <input
                name="password"
                type="password"
                autoComplete="current-password"
                required
              />
            </label>
          )}
          <label>
            Authenticator or recovery code
            <input name="code" autoComplete="one-time-code" required />
          </label>
          <button disabled={busy}>{busy ? "Turning off…" : "Turn off"}</button>
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => setTurningOff(false)}
          >
            Cancel
          </button>
        </form>
      ) : secret ? (
        <form onSubmit={enable} className="mfa-form">
          <p>Scan this with your authenticator app, then enter its code.</p>
          <PairingQr link={secret.url} label="QR code for your authenticator" />
          <p>
            Or type <code className="mfa-key">{secret.key}</code>
          </p>
          <p className="mfa-open">
            <a href={secret.url}>Open in an app on this device</a>
          </p>
          <label>
            Six-digit code
            <input
              name="code"
              inputMode="numeric"
              pattern="[0-9]{6}"
              autoComplete="one-time-code"
              required
            />
          </label>
          <button disabled={busy}>{busy ? "Turning on…" : "Turn on"}</button>
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => {
              setSecret(null);
              setError("");
            }}
          >
            Cancel
          </button>
        </form>
      ) : (
        <>
          <p>Ask for an authenticator code when you sign in.</p>
          <button disabled={busy} onClick={() => void begin()}>
            {busy ? "Starting…" : "Set up"}
          </button>
        </>
      )}
    </div>
  );
}
