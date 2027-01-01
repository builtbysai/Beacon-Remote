import { fullDate } from "./day-groups.js";
import { ProofFields, proofFailure, proofOf, useProof } from "./Proof.js";
import { useEffect, useState, type FormEvent } from "react";
import {
  browserSupportsWebAuthnAutofill,
  startAuthentication,
  startRegistration,
  WebAuthnAbortService,
  type PublicKeyCredentialCreationOptionsJSON,
  type PublicKeyCredentialRequestOptionsJSON,
} from "@simplewebauthn/browser";
import { api, ApiError } from "./api.js";
import type { EntryConfig } from "./AccountEntry.js";

// Passkey, Google and an emailed link; the password is the fallback (ADR 0075).

export type SignedIn = {
  ok?: true;
  mfaRequired?: true;
  challenge?: string;
};

const passkeys = () => typeof window.PublicKeyCredential === "function";
/** A sign-in challenge lasts ten minutes on the server; the passkeys offered in the field are asked for again before. */
const AUTOFILL_RENEW_MS = 9 * 60_000;

/**
 * Whether this browser offers passkeys in the address field itself (conditional mediation), so no separate button is
 * needed. Null until known.
 */
function useAutofill(): boolean | null {
  const [able, setAble] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    void (
      passkeys() ? browserSupportsWebAuthnAutofill() : Promise.resolve(false)
    )
      .catch(() => false)
      .then((yes) => {
        if (live) setAble(yes);
      });
    return () => {
      live = false;
    };
  }, []);
  return able;
}
const failed = (failure: unknown, otherwise: string) =>
  failure instanceof ApiError && failure.status === 429
    ? failure.message
    : otherwise;
/** The person closed the browser's own passkey window, which needs no error. */
const dismissed = (failure: unknown) =>
  failure instanceof Error &&
  (failure.name === "NotAllowedError" || failure.name === "AbortError");

let settingsNote = "";
/** How a trip to Google ended, from the address it came back to (#google=…); null for any other address. */
export function googleResult(
  hash: string,
): { page: string; message: string; challenge?: string } | null {
  const said = new URLSearchParams(hash.replace(/^#/, ""));
  const result = said.get("google");
  if (!result) return null;
  if (result === "ok") return { page: "/#computers", message: "" };
  if (result === "code")
    return {
      page: "/#signin",
      message: "",
      challenge: said.get("challenge") ?? undefined,
    };
  if (result === "connected" || result === "used") {
    settingsNote =
      result === "connected"
        ? "Google is connected. You can sign in with it now."
        : "That Google account already belongs to another Beacon Remote account.";
    return { page: "/#settings", message: "" };
  }
  const messages: Record<string, string> = {
    cancelled: "Google sign-in was cancelled.",
    "connect-first":
      "You already have an account. Sign in another way, then connect Google in Settings.",
    closed: "New accounts are not open here right now.",
  };
  return {
    page: "/#signin",
    message:
      messages[result] ?? "Google sign-in did not work. Please try again.",
  };
}

async function toGoogle(connect = false) {
  const { url } = await api<{ url: string }>(
    "auth/google/start",
    connect ? { connect } : {},
  );
  window.location.assign(url);
}

export function SignInMethods({
  config,
  onSignedIn,
  onPassword,
}: {
  config: EntryConfig;
  onSignedIn: (result: SignedIn) => Promise<void>;
  onPassword: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [sentTo, setSentTo] = useState("");
  const autofill = useAutofill();
  const [fieldFailed, setFieldFailed] = useState(false);
  // Counts the browser's own passkey windows: one ends the field's request, which starts again after it.
  const [round, setRound] = useState(0);
  // The passkeys this browser holds are offered in the address field, as the browser suggests saved addresses.
  const inField = autofill === true && config.emailRecovery && !fieldFailed;
  useEffect(() => {
    if (!inField || sentTo) return;
    let live = true;
    let renew: ReturnType<typeof setTimeout> | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let retries = 0;
    const listen = async (): Promise<void> => {
      let optionsJSON: PublicKeyCredentialRequestOptionsJSON;
      try {
        optionsJSON = await api<PublicKeyCredentialRequestOptionsJSON>(
          "auth/passkey/options",
          {},
        );
      } catch {
        // Then the button below takes its place.
        if (live) setFieldFailed(true);
        return;
      }
      if (!live) return;
      clearTimeout(renew);
      // A new request ends the one before it.
      renew = setTimeout(() => void listen(), AUTOFILL_RENEW_MS);
      try {
        const response = await startAuthentication({
          optionsJSON,
          useBrowserAutofill: true,
        });
        clearTimeout(renew);
        if (!live) return;
        setBusy(true);
        setError("");
        await onSignedIn(await api<SignedIn>("auth/passkey/login", response));
      } catch (failure) {
        if (!live) return;
        // Replaced by a newer request, or this page is going: nothing to do.
        if (failure instanceof Error && failure.name === "AbortError") return;
        // The person closed the browser's prompt: offer the passkeys in the field again.
        if (dismissed(failure)) {
          if (++retries <= 20) retry = setTimeout(() => void listen(), 1000);
          return;
        }
        setError(
          failed(
            failure,
            "That passkey did not work. Try another way to sign in.",
          ),
        );
        // Ready for another try, with a new challenge.
        if (failure instanceof ApiError && ++retries <= 20) void listen();
        else setFieldFailed(true);
      } finally {
        if (live) setBusy(false);
      }
    };
    void listen();
    return () => {
      live = false;
      clearTimeout(renew);
      clearTimeout(retry);
      WebAuthnAbortService.cancelCeremony();
    };
  }, [inField, sentTo, round]);

  async function attempt(work: () => Promise<void>, otherwise: string) {
    setBusy(true);
    setError("");
    try {
      await work();
    } catch (failure) {
      if (!dismissed(failure)) setError(failed(failure, otherwise));
    } finally {
      setBusy(false);
    }
  }
  const passkey = () =>
    attempt(async () => {
      const optionsJSON = await api<PublicKeyCredentialRequestOptionsJSON>(
        "auth/passkey/options",
        {},
      );
      const response = await startAuthentication({ optionsJSON });
      await onSignedIn(await api<SignedIn>("auth/passkey/login", response));
    }, "That passkey did not work. Try another way to sign in.").finally(() =>
      setRound((count) => count + 1),
    );
  function email(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const address = String(
      new FormData(event.currentTarget).get("email") ?? "",
    ).trim();
    void attempt(async () => {
      await api("auth/link", { email: address });
      setSentTo(address);
    }, "Email not sent. Try again in a few minutes.");
  }

  if (sentTo)
    return (
      <div className="sign-in-methods">
        <h1>Check your email</h1>
        <p role="status">
          If <strong>{sentTo}</strong> can sign in here, a link is on its way.
        </p>
        <button className="secondary" onClick={() => setSentTo("")}>
          Use another way
        </button>
      </div>
    );
  return (
    <div className="sign-in-methods">
      <h1>Sign in</h1>
      {config.google && (
        <button
          type="button"
          className="secondary with-mark"
          disabled={busy}
          onClick={() =>
            void attempt(
              () => toGoogle(),
              "Google sign-in did not start. Please try again.",
            )
          }
        >
          <GoogleMark />
          Continue with Google
        </button>
      )}
      {passkeys() && autofill !== null && !inField && (
        <button
          type="button"
          className="secondary with-mark"
          disabled={busy}
          onClick={() => void passkey()}
        >
          <svg viewBox="0 0 24 24" className="line-mark" aria-hidden="true">
            <circle cx="9" cy="8" r="4" />
            <path d="M2.5 20c.6-3.8 3-6 6.5-6 1 0 1.9.2 2.7.6M17.500 13.500a3 3 0 1 0-1.200 0V21l1.700-1.600-1-1.600 1.300-1.400z" />
          </svg>
          Sign in with a passkey
        </button>
      )}
      {config.emailRecovery && (
        <form onSubmit={email}>
          {(config.google || (passkeys() && autofill !== null && !inField)) && (
            <p className="sign-in-or" aria-hidden="true">
              or
            </p>
          )}
          <input
            name="email"
            type="email"
            aria-label="Email address"
            placeholder="Email address"
            // "webauthn" lets the browser offer this site's passkeys here; "username" keeps saved addresses offered.
            autoComplete={inField ? "username webauthn" : "email"}
            maxLength={254}
            required
          />
          <button disabled={busy}>Email me a sign-in link</button>
        </form>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <p className="note">
        {config.open && config.emailRecovery && (
          <span>
            New here? {config.google ? "Google or an" : "An"} emailed link makes
            your account.
          </span>
        )}
        <span className="sign-in-other">
          {inField && (
            // For a security key, or a passkey the field did not offer.
            <button
              type="button"
              className="link-button"
              disabled={busy}
              onClick={() => void passkey()}
            >
              Use a passkey
            </button>
          )}
          <button
            type="button"
            className="link-button use-password"
            onClick={onPassword}
          >
            Use a password
          </button>
        </span>
      </p>
    </div>
  );
}

function GoogleMark() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path
        fill="#4285F4"
        d="M23.500 12.270c0-.79-.07-1.540-.2-2.270H12v4.510h6.470a5.530 5.530 0 0 1-2.400 3.630v3h3.870c2.270-2.090 3.560-5.170 3.560-8.870z"
      />
      <path
        fill="#34A853"
        d="M12 24c3.240 0 5.950-1.080 7.940-2.910l-3.870-3c-1.080.72-2.450 1.160-4.070 1.160-3.130 0-5.780-2.110-6.730-4.960H1.280v3.090A12 12 0 0 0 12 24z"
      />
      <path
        fill="#FBBC05"
        d="M5.270 14.290a7.200 7.200 0 0 1 0-4.580V6.620H1.280a12 12 0 0 0 0 10.760z"
      />
      <path
        fill="#EA4335"
        d="M12 4.750c1.770 0 3.350.61 4.600 1.800l3.420-3.420A11.500 11.500 0 0 0 12 0 12 12 0 0 0 1.280 6.620l3.990 3.090C6.220 6.860 8.870 4.750 12 4.750z"
      />
    </svg>
  );
}

/** The page behind an emailed link. It waits for a press: mail scanners open links, and this one works once. */
export function EmailedLink({
  token,
  onSignedIn,
  onBack,
}: {
  token: string;
  onSignedIn: (result: SignedIn) => Promise<void>;
  onBack: () => void;
}) {
  const [state, setState] = useState<"ready" | "working" | "failed">("ready");
  async function use() {
    setState("working");
    try {
      await onSignedIn(await api<SignedIn>("auth/link/use", { token }));
    } catch {
      setState("failed");
    }
  }
  return state === "failed" ? (
    <>
      <h1>That link did not work</h1>
      <p role="alert">It may have expired or already been used.</p>
      <button onClick={onBack}>Get a new one</button>
    </>
  ) : (
    <>
      <h1>Sign in to Beacon Remote</h1>
      <button disabled={state === "working"} onClick={() => void use()}>
        {state === "working" ? "Signing in…" : "Sign in"}
      </button>
    </>
  );
}

type Passkey = {
  id: string;
  name: string;
  createdAt: string;
  lastUsedAt: string | null;
};
type Methods = {
  password: boolean;
  google: boolean;
  googleAvailable: boolean;
  email: boolean;
  recent: boolean;
  passkeys: Passkey[];
};
type Work = () => Promise<string>;
/**
 * What waits for this browser to prove itself again. It goes ahead once it has, except a new passkey: Safari lets a
 * page ask for one only straight after a press, so that press is asked for again.
 */
type Pending = { work: Work; press: boolean };

/** Proving again with a passkey this account already has, instead of signing out and in (as in Beacon View). */
async function confirmWithPasskey() {
  const optionsJSON = await api<PublicKeyCredentialRequestOptionsJSON>(
    "auth/passkey/confirm/options",
    {},
  );
  const response = await startAuthentication({ optionsJSON });
  await api("auth/passkey/confirm", response);
}

/** A name to tell passkeys apart by; the person sees it in the list. */
export function deviceName(agent: string): string {
  const system = /iPhone/.test(agent)
    ? "iPhone"
    : /iPad/.test(agent)
      ? "iPad"
      : /Android/.test(agent)
        ? "Android"
        : /Windows/.test(agent)
          ? "Windows"
          : /Mac OS/.test(agent)
            ? "Mac"
            : "This device";
  const browser = /Edg\//.test(agent)
    ? "Edge"
    : /Firefox\//.test(agent)
      ? "Firefox"
      : /Chrome\//.test(agent)
        ? "Chrome"
        : /Safari\//.test(agent)
          ? "Safari"
          : "";
  return browser ? `${system}, ${browser}` : system;
}

function PasswordChange({
  onSaved,
  onCancel,
}: {
  onSaved: () => void;
  onCancel: () => void;
}) {
  const proof = useProof();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    setBusy(true);
    setError("");
    try {
      await api("account/password", {
        ...proofOf(form),
        next: String(new FormData(form).get("next") ?? ""),
      });
      onSaved();
    } catch (failure) {
      setError(
        failure instanceof ApiError && failure.status === 422
          ? "That password is in a known data leak. Choose another one."
          : proofFailure(failure, "The current password or code did not work."),
      );
      setBusy(false);
    }
  }
  if (!proof) return <p role="status">Loading…</p>;
  return (
    <form className="mfa-form password-change" onSubmit={save}>
      <ProofFields proof={proof} />
      <label>
        New password
        <input
          name="next"
          type="password"
          autoComplete="new-password"
          placeholder="8 characters or more"
          minLength={8}
          maxLength={512}
          required
        />
      </label>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <button disabled={busy}>{busy ? "Saving…" : "Save password"}</button>
      <button
        type="button"
        className="secondary"
        disabled={busy}
        onClick={onCancel}
      >
        Cancel
      </button>
    </form>
  );
}

function PasskeyRow({
  passkey,
  busy,
  onRename,
  onRemove,
}: {
  passkey: Passkey;
  busy: boolean;
  onRename: (name: string) => Promise<boolean>;
  onRemove: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(passkey.name);
  const [asking, setAsking] = useState(false);
  if (editing)
    return (
      <li className="passkey-row">
        <form
          className="passkey-name"
          onSubmit={(event) => {
            event.preventDefault();
            void onRename(name).then((done) => done && setEditing(false));
          }}
        >
          <input
            aria-label="Passkey name"
            value={name}
            onChange={(event) => setName(event.target.value)}
            maxLength={60}
            required
            autoFocus
            onKeyDown={(event) => {
              if (event.key !== "Escape") return;
              event.stopPropagation();
              setEditing(false);
            }}
          />
          <button disabled={busy || !name.trim()}>Save</button>
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => setEditing(false)}
          >
            Cancel
          </button>
        </form>
      </li>
    );
  return (
    <li className="passkey-row">
      <strong>{passkey.name}</strong>
      <span>
        {passkey.lastUsedAt
          ? `Last used ${fullDate(passkey.lastUsedAt)}`
          : `Added ${fullDate(passkey.createdAt)}`}
      </span>
      {asking ? (
        <span className="passkey-ask" role="group" aria-label="Remove passkey">
          <button
            className="danger"
            disabled={busy}
            onClick={() => {
              setAsking(false);
              onRemove();
            }}
          >
            Remove
          </button>
          <button
            className="secondary"
            disabled={busy}
            onClick={() => setAsking(false)}
          >
            Keep
          </button>
        </span>
      ) : (
        <>
          <button
            className="secondary"
            disabled={busy}
            aria-label={`Rename passkey ${passkey.name}`}
            onClick={() => {
              setName(passkey.name);
              setEditing(true);
            }}
          >
            Rename
          </button>
          <button
            className="secondary"
            disabled={busy}
            aria-label={`Remove passkey ${passkey.name}`}
            onClick={() => setAsking(true)}
          >
            Remove
          </button>
        </>
      )}
    </li>
  );
}

export function SignInSettings() {
  const [methods, setMethods] = useState<Methods | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState(settingsNote);
  const [newPassword, setNewPassword] = useState(false);
  const [naming, setNaming] = useState<string | null>(null);
  // An action the server refused until this browser proves itself again.
  const [pending, setPending] = useState<Pending | null>(null);
  useEffect(() => {
    settingsNote = "";
    void load();
  }, []);
  async function load() {
    try {
      setMethods(await api<Methods>("auth/methods"));
    } catch {
      setError("Could not load your sign-in methods.");
    }
  }
  const canConfirm = Boolean(methods?.passkeys.length) && passkeys();
  async function change(
    work: Work,
    press = false,
    conflict = "That is the only way you can sign in. Add another one first.",
  ): Promise<boolean> {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      setNotice(await work());
      return true;
    } catch (failure) {
      if (failure instanceof ApiError && failure.status === 403 && canConfirm)
        setPending({ work, press });
      else if (!dismissed(failure))
        setError(
          failure instanceof ApiError && failure.status === 403
            ? "Sign out and in again first."
            : failure instanceof ApiError && failure.status === 409
              ? conflict
              : failure instanceof Error && failure.name === "InvalidStateError"
                ? "This device already has a passkey for your account."
                : failed(failure, "That did not work. Please try again."),
        );
      return false;
    } finally {
      await load();
      setBusy(false);
    }
  }
  async function confirm() {
    const waiting = pending;
    setBusy(true);
    setError("");
    try {
      await confirmWithPasskey();
      setPending(null);
    } catch (failure) {
      if (!dismissed(failure))
        setError(failed(failure, "That passkey did not work. Try again."));
      setBusy(false);
      return;
    }
    setBusy(false);
    if (waiting?.press) setNotice("Confirmed. Press Create passkey to finish.");
    else if (waiting) await change(waiting.work);
  }
  const add = (name: string) =>
    change(
      async () => {
        const optionsJSON = await api<PublicKeyCredentialCreationOptionsJSON>(
          "auth/passkey/new",
          {},
        );
        const response = await startRegistration({ optionsJSON });
        await api("auth/passkey/add", { name, response });
        setNaming(null);
        return "Passkey added. You can sign in with it now.";
      },
      true,
      "That is the most passkeys an account can have. Remove one first.",
    );
  const remove = (what: { google: true } | { passkey: string }) =>
    change(async () => {
      await api("auth/methods/remove", what);
      return "Removed.";
    });
  const rename = (passkey: string, name: string) =>
    change(async () => {
      await api("auth/passkey/rename", { passkey, name: name.trim() });
      return "";
    });

  return (
    <div className="quiet-panel">
      <h2>Ways to sign in</h2>
      {pending && (
        <div className="notice passkey-confirm" role="status">
          <span>
            Confirm it’s you to go on. No passkey on this device? Sign out and
            in again.
          </span>
          <button disabled={busy} onClick={() => void confirm()}>
            Confirm with a passkey
          </button>
          <button
            className="secondary"
            disabled={busy}
            onClick={() => setPending(null)}
          >
            Cancel
          </button>
        </div>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {notice && (
        <p role="status" className="notice">
          {notice}
        </p>
      )}
      {!methods ? (
        !error && <p role="status">Loading…</p>
      ) : (
        <>
          <ul className="history-list">
            {methods.passkeys.map((passkey) => (
              <PasskeyRow
                key={passkey.id}
                passkey={passkey}
                busy={busy}
                onRename={(name) => rename(passkey.id, name)}
                onRemove={() => void remove({ passkey: passkey.id })}
              />
            ))}
            {methods.google && (
              <li>
                <strong>Google</strong>
                <button
                  className="secondary"
                  disabled={busy}
                  onClick={() => void remove({ google: true })}
                >
                  Remove
                </button>
              </li>
            )}
            <li>
              <strong>Password</strong>
              <span>{methods.password ? "Set" : "None needed"}</span>
              <button
                className="secondary"
                disabled={busy}
                aria-expanded={newPassword}
                onClick={() => setNewPassword(!newPassword)}
              >
                {methods.password ? "Change" : "Add"}
              </button>
            </li>
          </ul>
          {newPassword && (
            <PasswordChange
              onCancel={() => setNewPassword(false)}
              onSaved={() => {
                setNewPassword(false);
                setError("");
                setNotice("Password saved. Other browsers were signed out.");
                void load();
              }}
            />
          )}
          {naming !== null && (
            <form
              className="passkey-name passkey-new"
              onSubmit={(event) => {
                event.preventDefault();
                if (naming.trim()) void add(naming.trim());
              }}
            >
              <label htmlFor="passkey-new-name">Passkey name</label>
              <input
                id="passkey-new-name"
                value={naming}
                onChange={(event) => setNaming(event.target.value)}
                maxLength={60}
                required
                autoFocus
              />
              <button disabled={busy || !naming.trim()}>
                {busy ? "Waiting for your device…" : "Create passkey"}
              </button>
              <button
                type="button"
                className="secondary"
                disabled={busy}
                onClick={() => setNaming(null)}
              >
                Cancel
              </button>
            </form>
          )}
          {passkeys() && naming === null && (
            <button
              disabled={busy}
              onClick={() => setNaming(deviceName(navigator.userAgent))}
            >
              Add a passkey
            </button>
          )}{" "}
          {methods.googleAvailable && !methods.google && (
            <button
              className="secondary"
              disabled={busy}
              onClick={() =>
                void change(async () => {
                  await toGoogle(true);
                  return "";
                })
              }
            >
              Connect Google
            </button>
          )}
          {methods.email && methods.passkeys.length > 0 && (
            <p className="note">
              Lost a device? Remove its passkey here. An emailed link still
              signs you in.
            </p>
          )}
        </>
      )}
    </div>
  );
}
