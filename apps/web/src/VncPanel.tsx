import RFB from "@novnc/novnc";
import { useEffect, useRef, useState } from "react";
import { type PagePort } from "./page-port.js";
import { validTarget } from "./port-tunnels.js";
import { remembered } from "./remembered.js";
import { BACKSPACE, keysym } from "./vnc-keys.js";

type Target = { host: string; port: number };
const name = ({ host, port }: Target) =>
  port === 5900 ? host : `${host}:${port}`;
const targets = remembered(
  "vnc",
  (one): one is Target => {
    const { host, port } = (one ?? {}) as Record<string, unknown>;
    return (
      typeof host === "string" &&
      typeof port === "number" &&
      validTarget(host, port)
    );
  },
  name,
);
const FIELDS: Record<string, string> = {
  username: "User",
  password: "Password",
  target: "Session",
};
type Said = {
  types?: string[];
  publickey?: Uint8Array<ArrayBuffer>;
  clean?: boolean;
};
const hasTouch = matchMedia("(any-pointer: coarse)").matches;

/** ADR 0114: the screen of another device in the computer's network, over the tunnel. */
export default function VncPanel({
  machineId,
  ready,
  connect,
  onClose,
}: {
  machineId: string;
  /** The computer's side of the tunnel is there. */
  ready: boolean;
  connect: (host: string, port: number) => PagePort;
  onClose: () => void;
}) {
  const [known, setKnown] = useState(() => targets.list(machineId));
  const [host, setHost] = useState("");
  const [port, setPort] = useState("5900");
  const [target, setTarget] = useState<Target | null>(null);
  const [status, setStatus] = useState("");
  const [shown, setShown] = useState(false);
  const [asked, setAsked] = useState<string[]>([]);
  const [key, setKey] = useState("");
  const screen = useRef<HTMLDivElement>(null);
  const rfb = useRef<RFB | null>(null);
  const keys = useRef<HTMLTextAreaElement>(null);
  const typed = { host: host.trim(), port: Number(port) };
  const valid = validTarget(typed.host, typed.port);

  useEffect(() => {
    if (!target || !ready || !screen.current) return;
    let over = false;
    let refused = "";
    setStatus("Connecting…");
    const channel = connect(target.host, target.port);
    const client = new RFB(screen.current, channel, { shared: true });
    rfb.current = client;
    client.scaleViewport = true;
    client.background = "transparent";
    const on = (event: string, then: (detail: Said) => void) =>
      client.addEventListener(event, (said) => {
        if (!over) then((said as CustomEvent).detail ?? {});
      });
    on("connect", () => {
      setShown(true);
      setStatus("");
      client.focus();
    });
    on("credentialsrequired", ({ types }) => setAsked(types ?? []));
    on("serververification", ({ publickey }) => {
      void crypto.subtle
        .digest("SHA-256", publickey ?? new Uint8Array())
        .then((hash) => {
          if (!over)
            setKey(
              [...new Uint8Array(hash).slice(0, 8)]
                .map((byte) => byte.toString(16).padStart(2, "0"))
                .join(" "),
            );
        });
    });
    on("securityfailure", () => (refused = "It did not accept that."));
    on("disconnect", ({ clean }) => {
      const why = channel.ended;
      rfb.current = null;
      setShown(false);
      setAsked([]);
      setKey("");
      setTarget(null);
      setStatus(
        refused ||
          (why === "refused"
            ? `The computer could not reach ${name(target)}.`
            : why === "locked"
              ? "The computer is locked."
              : why === "too-many"
                ? "Too many connections at once."
                : clean
                  ? "Ended."
                  : "The connection ended."),
      );
    });
    return () => {
      over = true;
      rfb.current = null;
      client.disconnect();
    };
  }, [target, ready, connect]);

  const open = (next: Target) => {
    setKnown(targets.remember(machineId, next));
    setTarget(next);
  };
  return (
    <section
      className="terminal-panel vnc-panel"
      aria-label="VNC"
      onKeyDown={(event) => event.stopPropagation()}
    >
      <header>
        <strong>VNC</strong>
        <span role="status">{status || (target && name(target))}</span>
        {shown && (
          <button
            type="button"
            className="secondary"
            onClick={() => rfb.current?.sendCtrlAltDel()}
          >
            Ctrl+Alt+Del
          </button>
        )}
        {shown && hasTouch && (
          <button
            type="button"
            className="secondary"
            onClick={() => {
              keys.current?.focus();
              keys.current?.setSelectionRange(1, 1);
            }}
          >
            Keyboard
          </button>
        )}
        {target && (
          <button
            type="button"
            className="secondary"
            onClick={() => {
              setTarget(null);
              setShown(false);
              setAsked([]);
              setKey("");
              setStatus("");
            }}
          >
            Disconnect
          </button>
        )}
        <button type="button" className="secondary" onClick={onClose}>
          Close
        </button>
        {!target && (
          <div className="ssh-form">
            {known.length > 0 && (
              <ul>
                {known.map((one) => (
                  <li key={name(one)}>
                    <button type="button" onClick={() => open(one)}>
                      {name(one)}
                    </button>
                    <button
                      type="button"
                      aria-label={`Forget ${name(one)}`}
                      onClick={() => setKnown(targets.forget(machineId, one))}
                    >
                      ×
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (valid) open(typed);
              }}
            >
              <label>
                Device
                <input
                  value={host}
                  onChange={(event) => setHost(event.target.value)}
                  maxLength={253}
                  spellCheck={false}
                  autoCapitalize="none"
                  autoComplete="off"
                  placeholder="Name or address"
                  autoFocus={known.length === 0}
                />
              </label>
              <label className="ssh-port">
                Port
                <input
                  value={port}
                  onChange={(event) =>
                    setPort(event.target.value.replace(/\D/g, "").slice(0, 5))
                  }
                  inputMode="numeric"
                />
              </label>
              <button type="submit" disabled={!valid}>
                Connect
              </button>
            </form>
          </div>
        )}
        {asked.length > 0 && (
          <div className="ssh-form">
            <form
              onSubmit={(event) => {
                event.preventDefault();
                const given = new FormData(event.currentTarget);
                rfb.current?.sendCredentials(
                  Object.fromEntries(
                    asked.map((field) => [field, String(given.get(field))]),
                  ),
                );
                setAsked([]);
              }}
            >
              {asked.map((field, index) => (
                <label key={field}>
                  {FIELDS[field] ?? field}
                  <input
                    name={field}
                    type={field === "password" ? "password" : "text"}
                    autoComplete="off"
                    autoFocus={index === 0}
                  />
                </label>
              ))}
              <button type="submit">Sign in</button>
            </form>
          </div>
        )}
        {key && (
          <div className="ssh-form">
            <form
              onSubmit={(event) => {
                event.preventDefault();
                setKey("");
                rfb.current?.approveServer();
              }}
            >
              <p>
                Its key: <code>{key}</code>
              </p>
              <button type="submit">It is the right device</button>
            </form>
          </div>
        )}
      </header>
      <div className="vnc-screen" ref={screen} />
      <textarea
        ref={keys}
        className="vnc-keys"
        aria-label="Typing"
        autoCapitalize="none"
        autoComplete="off"
        spellCheck={false}
        tabIndex={-1}
        // One space stays in it, so that Backspace always has something to delete.
        defaultValue=" "
        onInput={(event) => {
          const field = event.currentTarget;
          const text = field.value;
          if (text === "") rfb.current?.sendKey(BACKSPACE, "Backspace");
          // Usually typed behind the space; before it where the browser put the cursor there.
          const added = text.startsWith(" ")
            ? text.slice(1)
            : text.slice(0, -1);
          for (const character of added)
            rfb.current?.sendKey(keysym(character), null);
          field.value = " ";
          field.setSelectionRange(1, 1);
        }}
      />
    </section>
  );
}
