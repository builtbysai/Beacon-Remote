import { useEffect, useState, type FormEvent } from "react";
import { api, ApiError } from "./api.js";

type Config = { open: boolean; emailRecovery: boolean; google: boolean };
export type EntryConfig = Config & {
  /** Loading, known, or unknown because the server could not be asked (not the same as "closed"). */
  state: "loading" | "ready" | "unavailable";
  retry: () => void;
};

// Whether this server can send mail: sign-up and email recovery are offered only when it can. A failed check is
// reported as unknown with a retry, never as "sign-up is closed".
export function useEntryConfig(): EntryConfig {
  const [config, setConfig] = useState<Config>({
    open: false,
    emailRecovery: false,
    google: false,
  });
  const [state, setState] = useState<EntryConfig["state"]>("loading");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let live = true;
    setState("loading");
    api<Config>("signup/config")
      .then((result) => {
        if (!live) return;
        setConfig(result);
        setState("ready");
      })
      .catch(() => {
        if (live) setState("unavailable");
      });
    return () => {
      live = false;
    };
  }, [attempt]);
  return { ...config, state, retry: () => setAttempt((value) => value + 1) };
}

/** The sign-up or reset link of a server that does not offer it: say so, instead of a form that can only fail. */
function NotOffered({
  title,
  text,
  onSignIn,
}: {
  title: string;
  text: string;
  onSignIn: () => void;
}) {
  return (
    <>
      <h1>{title}</h1>
      <p>{text}</p>
      <p className="note">
        <a href="#signin" onClick={onSignIn}>
          Back to sign in
        </a>
      </p>
    </>
  );
}

export function SignupForm({
  onSignIn,
  closed = false,
}: {
  onSignIn: () => void;
  /** This server takes no sign-ups: accounts come by invitation. */
  closed?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [sentTo, setSentTo] = useState<string | null>(null);
  const [resent, setResent] = useState(false);
  const [closedNow, setClosedNow] = useState(false);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const email = String(form.get("email") ?? "").trim();
    setBusy(true);
    setError("");
    try {
      await api("signup", { email, password: form.get("password") });
      setSentTo(email);
    } catch (failure) {
      // Sign-up closed since this page loaded.
      if (failure instanceof ApiError && failure.status === 404) {
        setClosedNow(true);
        return;
      }
      setError(
        failure instanceof ApiError && failure.status === 503
          ? "Email not sent. Try again in a few minutes."
          : failure instanceof ApiError &&
              (failure.status === 429 || failure.status === 422)
            ? failure.message
            : "Check the address and use a password of at least 8 characters.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function resend() {
    if (!sentTo) return;
    setBusy(true);
    try {
      await api("signup/resend", { email: sentTo });
      setResent(true);
    } catch {
      setError("We could not send another email just now.");
    } finally {
      setBusy(false);
    }
  }

  if (closed || closedNow)
    return (
      <NotOffered
        title="Accounts are by invitation"
        text="Ask whoever runs this Beacon Remote for an invitation. It comes by email with a link to set up your account."
        onSignIn={onSignIn}
      />
    );
  if (sentTo)
    return (
      <>
        <h1>Check your email</h1>
        <p role="status">
          If {sentTo} can be used, a confirmation link is on its way. It works
          once and expires in 24 hours.
        </p>
        <button
          className="secondary"
          disabled={busy || resent}
          onClick={() => void resend()}
        >
          {resent ? "Sent again" : "Send the link again"}
        </button>
        {error && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        <p className="note">
          <a href="#signin" onClick={onSignIn}>
            Back to sign in
          </a>
        </p>
      </>
    );
  return (
    <>
      <h1>Create your account</h1>
      <form onSubmit={submit}>
        <label>
          Email address
          <input
            name="email"
            type="email"
            autoComplete="email"
            maxLength={254}
            required
            autoFocus
          />
        </label>
        <label>
          Password
          <input
            name="password"
            type="password"
            autoComplete="new-password"
            placeholder="8 characters or more"
            minLength={8}
            maxLength={512}
            required
          />
        </label>
        <button disabled={busy}>{busy ? "Creating…" : "Create account"}</button>
      </form>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <p className="note">
        Already have an account?{" "}
        <a href="#signin" onClick={onSignIn}>
          Sign in
        </a>
      </p>
    </>
  );
}

export function ForgotForm({
  onSignIn,
  closed = false,
}: {
  onSignIn: () => void;
  /** This server sends no email, so it cannot send a reset link. */
  closed?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [sent, setSent] = useState(false);
  if (closed)
    return (
      <NotOffered
        title="Reset your password"
        text="This server can’t send email, so it can’t send a reset link. Sign in another way if you set one up, or ask whoever runs it for help."
        onSignIn={onSignIn}
      />
    );
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const email = String(new FormData(event.currentTarget).get("email") ?? "");
    setBusy(true);
    setError("");
    try {
      await api("account/recover/request", { email: email.trim() });
      setSent(true);
    } catch (failure) {
      setError(
        failure instanceof ApiError && failure.status === 429
          ? failure.message
          : "Email not sent. Try again in a few minutes.",
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <h1>Reset your password</h1>
      {sent ? (
        <p role="status">
          If that address has an account, a reset link is on its way.
        </p>
      ) : (
        <form onSubmit={submit}>
          <label>
            Email address
            <input
              name="email"
              type="email"
              autoComplete="email"
              maxLength={254}
              required
              autoFocus
            />
          </label>
          <button disabled={busy}>Send reset link</button>
        </form>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <p className="note">
        <a href="#signin" onClick={onSignIn}>
          Back to sign in
        </a>
      </p>
    </>
  );
}

/** Waits for a press: mail scanners open links, and must not confirm an account somebody else made with this address. */
export function VerifyEmail({
  token,
  onDone,
}: {
  token: string;
  onDone: () => void;
}) {
  const [state, setState] = useState<
    "ready" | "working" | "ok" | "confirmed" | "failed"
  >("ready");
  async function confirm() {
    setState("working");
    try {
      // Opened in another browser than the one that signed up, the link confirms the address and asks for a sign-in.
      const result = await api<{ signIn?: boolean }>("signup/verify", {
        token,
      });
      setState(result.signIn ? "confirmed" : "ok");
    } catch {
      setState("failed");
    }
  }
  return (
    <>
      <h1>
        {state === "ok" || state === "confirmed"
          ? "Email confirmed"
          : state === "failed"
            ? "That link did not work"
            : "Confirm your email"}
      </h1>
      {(state === "ready" || state === "working") && (
        <button disabled={state === "working"} onClick={() => void confirm()}>
          {state === "working" ? "Confirming…" : "Confirm email"}
        </button>
      )}
      {state === "ok" && (
        <>
          <p role="status">Your account is ready and you are signed in.</p>
          <button onClick={onDone}>Continue</button>
        </>
      )}
      {state === "confirmed" && (
        <>
          <p role="status">Your account is ready. Sign in to continue.</p>
          <button onClick={onDone}>Sign in</button>
        </>
      )}
      {state === "failed" && (
        <p role="alert">It expired or was used. Sign in for a new one.</p>
      )}
      {state === "failed" && (
        <p className="note">
          <a href="#signin" onClick={onDone}>
            Go to sign in
          </a>
        </p>
      )}
    </>
  );
}
