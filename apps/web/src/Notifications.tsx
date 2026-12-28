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

const LOOK_EVERY = 60_000;

/** The bell: what happened on the account and its computers, newest first. Opening it marks everything shown as seen. */
export function Notifications() {
  const [items, setItems] = useState<Notification[] | null>(null);
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const showing = useRef(false);
  showing.current = open;
  useEffect(() => {
    let live = true;
    const look = () => {
      // An open list does not change under the reader.
      if (document.visibilityState !== "visible" || showing.current) return;
      api<{ notifications: Notification[] }>("notifications")
        .then((result) => live && setItems(result.notifications))
        .catch(() => undefined);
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
  const unread = items?.filter((item) => item.unread).length ?? 0;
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
          if (unread && items?.[0])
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
