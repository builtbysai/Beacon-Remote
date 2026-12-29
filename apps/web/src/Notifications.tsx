import { useEffect, useRef, useState } from "react";
import { api } from "./api.js";
import { when } from "./when.js";

type Notification = {
  id: string;
  kind: string;
  title: string;
  detail: string[];
  at: string;
  unread: boolean;
};

/** A Windows prompt that waits on a computer now (ADR 0103). */
export type Prompt = {
  id: string;
  kind: "windows" | "person";
  machineId: string;
  name: string;
  program: string;
  publisher: string;
};
export const promptText = ({ name, program, publisher }: Prompt) =>
  [name, program, publisher].filter(Boolean).join(" · ");

/** A prompt waits two minutes only. */
const LOOK_EVERY = 20_000;

/** The bell: what happened on the account and its computers, newest first. Opening it marks everything shown as seen. */
export function Notifications({
  onAnswer,
}: {
  onAnswer: (machineId: string) => void;
}) {
  const [prompts, setPrompts] = useState<Prompt[]>([]);
  const [items, setItems] = useState<Notification[] | null>(null);
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const showing = useRef(false);
  showing.current = open;
  useEffect(() => {
    let live = true;
    const look = () => {
      if (document.visibilityState !== "visible") return;
      api<{ notifications: Notification[]; prompts?: Prompt[] }>(
        "notifications",
      )
        .then((result) => {
          if (!live) return;
          setPrompts(result.prompts ?? []);
          // An open list does not change under the reader.
          if (!showing.current) setItems(result.notifications);
        })
        .catch(() => live && setPrompts([]));
    };
    look();
    const timer = window.setInterval(look, LOOK_EVERY);
    document.addEventListener("visibilitychange", look);
    return () => {
      live = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", look);
    };
  }, []);
  useEffect(() => {
    if (!open) return;
    const dismiss = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) close();
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [open]);
  function close() {
    setOpen(false);
    setItems((all) => all?.map((item) => ({ ...item, unread: false })) ?? all);
  }
  const unread =
    prompts.length + (items?.filter((item) => item.unread).length ?? 0);
  return (
    <div
      className="account-menu notifications"
      ref={root}
      onKeyDown={(event) => {
        if (!open || event.key !== "Escape") return;
        event.preventDefault();
        close();
        trigger.current?.focus();
      }}
    >
      <button
        type="button"
        ref={trigger}
        className="account-trigger"
        aria-label={unread ? `Notifications, ${unread} new` : "Notifications"}
        title="Notifications"
        aria-expanded={open}
        onClick={() => {
          if (open) return close();
          setOpen(true);
          if (items?.[0]?.unread)
            void api("notifications/seen", { newest: items[0].id }).catch(
              () => undefined,
            );
        }}
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.8"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 2h-15z" />
          <path d="M10 21h4" />
        </svg>
        {unread > 0 && <span className="unread-dot" />}
      </button>
      {open && (
        <section
          className="account-popover notifications-list"
          aria-label="Notifications"
        >
          <h2>Notifications</h2>
          {prompts.map((prompt) => (
            <button
              key={prompt.id}
              type="button"
              className="prompt-waiting"
              data-private="notifications"
              onClick={() => {
                close();
                onAnswer(prompt.machineId);
              }}
            >
              <strong>
                {prompt.kind === "person"
                  ? "Someone wants to connect"
                  : "Windows asks for permission"}
              </strong>
              <span>{promptText(prompt)}</span>
              <span className="prompt-open">Connect to answer</span>
            </button>
          ))}
          {items?.length ? (
            <ul>
              {items.map((item) => (
                <li key={item.id}>
                  <a
                    href={
                      /^computer-(online|offline)$/.test(item.kind)
                        ? "#computers"
                        : `#notice=${item.id}`
                    }
                    className={item.unread ? "is-new" : undefined}
                    data-private="notifications"
                    onClick={close}
                  >
                    <strong>{item.title.replace(/\.$/, "")}</strong>
                    {item.detail[0] && <span>{item.detail.join(" · ")}</span>}
                    <time dateTime={item.at}>{when(item.at)}</time>
                  </a>
                </li>
              ))}
            </ul>
          ) : (
            <p>{items ? "Nothing yet." : "Could not load these."}</p>
          )}
          <a href="#settings" onClick={close}>
            Notification settings
          </a>
        </section>
      )}
    </div>
  );
}
