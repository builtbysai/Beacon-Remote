import { useEffect, useState, useSyncExternalStore } from "react";
import { api, ApiError } from "./api.js";
import { Character } from "./Characters.js";
import { Dialog } from "./Dialog.js";

let open = false;
const listeners = new Set<() => void>();
const show = (next: boolean) => {
  open = next;
  listeners.forEach((listener) => listener());
};
/** Opens the form from anywhere; `Contact` in main.tsx shows it. */
export const openContact = () => show(true);

/** The browser and system, in words the sender can read before sending them. */
export function deviceWords(agent: string): string {
  const browser =
    /Edg\//.exec(agent) !== null
      ? "Edge"
      : /Firefox\//.exec(agent) !== null
        ? "Firefox"
        : /Chrome\//.exec(agent) !== null
          ? "Chrome"
          : /Safari\//.exec(agent) !== null
            ? "Safari"
            : "Another browser";
  const system = /Windows/.test(agent)
    ? "Windows"
    : /Android/.test(agent)
      ? "Android"
      : /iPhone|iPad/.test(agent)
        ? "iOS"
        : /Mac OS/.test(agent)
          ? "macOS"
          : /Linux/.test(agent)
            ? "Linux"
            : "another system";
  return `${browser} on ${system}`;
}

const TOPICS = [
  ["question", "Question"],
  ["problem", "Problem"],
  ["idea", "Idea"],
] as const;

export function Contact({ signedIn }: { signedIn: boolean }) {
  const shown = useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => open,
  );
  return shown ? (
    <ContactForm signedIn={signedIn} onClose={() => show(false)} />
  ) : null;
}

function ContactForm({
  signedIn,
  onClose,
}: {
  signedIn: boolean;
  onClose: () => void;
}) {
  const [topic, setTopic] = useState<(typeof TOPICS)[number][0]>("question");
  const [email, setEmail] = useState("");
  const [busy, setBusy] = useState(false);
  const [sent, setSent] = useState(false);
  const [error, setError] = useState("");
  const [withDetails, setWithDetails] = useState(true);
  const details = `${deviceWords(navigator.userAgent)}, ${window.innerWidth} × ${window.innerHeight}`;
  useEffect(() => {
    if (!signedIn) return;
    void api<{ email: string }>("account")
      .then((account) => setEmail((typed) => typed || account.email))
      .catch(() => undefined);
  }, [signedIn]);
  if (sent)
    return (
      <Dialog title="Sent" titleId="contact-title" onClose={onClose}>
        <div className="contact-sent" role="status">
          <Character tone="mint" mood="happy" className="empty-char" />
          <p>Thank you. We answer to {email}.</p>
          <button type="button" onClick={onClose}>
            Done
          </button>
        </div>
      </Dialog>
    );
  return (
    <Dialog
      title="Contact us"
      titleId="contact-title"
      onClose={onClose}
      aria-busy={busy}
    >
      <form
        className="contact-form"
        onSubmit={(event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          setBusy(true);
          setError("");
          api("contact", {
            topic,
            email,
            message: form.get("message"),
            website: form.get("website") || undefined,
            details: topic === "problem" && withDetails ? details : undefined,
          })
            .then(() => setSent(true))
            .catch((failure: unknown) =>
              setError(
                failure instanceof ApiError && failure.status === 429
                  ? "That was a lot of messages. Try again in an hour."
                  : failure instanceof ApiError && failure.status === 400
                    ? "Check your email address and write a little more."
                    : "It could not be sent. Your text is still here; try again in a moment.",
              ),
            )
            .finally(() => setBusy(false));
        }}
      >
        <div className="filter-chips" role="group" aria-label="About">
          {TOPICS.map(([value, label]) => (
            <button
              key={value}
              type="button"
              className="chip"
              aria-pressed={topic === value}
              onClick={() => setTopic(value)}
            >
              {label}
            </button>
          ))}
        </div>
        <label>
          Your email
          <input
            type="email"
            name="email"
            autoComplete="email"
            required
            maxLength={254}
            value={email}
            onChange={(event) => setEmail(event.target.value)}
          />
        </label>
        <label>
          Message
          <textarea
            name="message"
            required
            minLength={5}
            maxLength={4000}
            rows={6}
            placeholder={
              topic === "problem"
                ? "What did you do, and what happened?"
                : undefined
            }
          />
        </label>
        {/* Left empty by people: it is out of sight and skipped by the Tab key. */}
        <input
          className="contact-website"
          name="website"
          tabIndex={-1}
          autoComplete="off"
          aria-hidden="true"
        />
        {topic === "problem" && (
          <label className="check">
            <input
              type="checkbox"
              checked={withDetails}
              onChange={(event) => setWithDetails(event.target.checked)}
            />
            Include: {details}
          </label>
        )}
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <button type="submit" disabled={busy}>
          {busy ? "Sending…" : "Send"}
        </button>
      </form>
    </Dialog>
  );
}
