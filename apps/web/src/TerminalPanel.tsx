import { useEffect, useRef, useState } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { SshForm } from "./SshForm.js";
import type {
  Finishing,
  TerminalClient,
  TerminalState,
} from "./terminal-client.js";

/**
 * xterm.js writes its colours and sizes into <style> elements, which the site's content policy rightly ignores. The same
 * text is given to the browser as a constructed style sheet, which the policy allows, so the policy stays strict.
 */
function adoptStyles(root: HTMLElement) {
  const sheet = new CSSStyleSheet();
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  const copy = () =>
    sheet.replaceSync(
      [...root.querySelectorAll("style")]
        .map((style) => style.textContent)
        .join("\n"),
    );
  let last = "";
  const observer = new MutationObserver((changes) => {
    if (
      !changes.some(
        ({ target, addedNodes }) =>
          target instanceof HTMLStyleElement ||
          [...addedNodes].some((node) => node instanceof HTMLStyleElement),
      )
    )
      return;
    const text = [...root.querySelectorAll("style")]
      .map((style) => style.textContent)
      .join();
    if (text === last) return;
    last = text;
    copy();
  });
  observer.observe(root, { childList: true, subtree: true });
  copy();
  return () => {
    observer.disconnect();
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter(
      (adopted) => adopted !== sheet,
    );
  };
}

// Keys a phone's keyboard does not have.
const KEYS: [string, string, string][] = [
  ["Esc", "\x1b", "Escape"],
  ["Tab", "\t", "Tab"],
  ["Ctrl+C", "\x03", "Control C, stop the running command"],
  ["↑", "\x1b[A", "Up"],
  ["↓", "\x1b[B", "Down"],
  ["←", "\x1b[D", "Left"],
  ["→", "\x1b[C", "Right"],
];

/** How long a terminal may run on alone (ADR 0080, item 9). */
const FINISH_MINUTES = [30, 60, 120] as const;
const minutesLabel = (minutes: number) =>
  minutes >= 60 ? `${minutes / 60} h` : `${minutes} min`;

export function TerminalPanel({
  machineId,
  client,
  hidden,
  finishAllowed = false,
  onShowDesktop,
  onClose,
}: {
  machineId: string;
  /** The owner allows this computer's terminals to finish their work after a disconnect. */
  finishAllowed?: boolean;
  /** The open channel, or null while it is on its way (also after a reconnection). */
  client: TerminalClient | null;
  hidden: boolean;
  onShowDesktop: () => void;
  onClose: () => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const terminal = useRef<Terminal | null>(null);
  const current = useRef(client);
  current.current = client;
  const [state, setState] = useState<TerminalState | "opening">("opening");
  const [ssh, setSsh] = useState(false);
  // The choice lasts across reconnections, so a new channel asks for it again with its start.
  const wantFinish = useRef<number | null>(null);
  const [finishing, setFinishing] = useState<Finishing | null>(null);
  const panel = useRef<HTMLElement>(null);
  // A phone's keyboard lies over the page: the terminal ends where it begins, so the last line and the keys stay in view.
  useEffect(() => {
    const view = window.visualViewport;
    if (!view || !matchMedia("(any-pointer: coarse)").matches) return;
    const fit = () => {
      const covered = window.innerHeight - view.height - view.offsetTop;
      panel.current?.style.setProperty(
        "bottom",
        // Less than this is a browser bar, not a keyboard. While zoomed in, the height says nothing about one.
        view.scale === 1 && covered > 100 ? `${Math.round(covered)}px` : "0px",
      );
    };
    view.addEventListener("resize", fit);
    view.addEventListener("scroll", fit);
    fit();
    return () => {
      view.removeEventListener("resize", fit);
      view.removeEventListener("scroll", fit);
    };
  }, []);
  useEffect(() => {
    const element = host.current!;
    const term = new Terminal({
      cursorBlink: true,
      fontFamily:
        '"Cascadia Mono", Consolas, "SF Mono", Menlo, "Roboto Mono", monospace',
      fontSize: 14,
      scrollback: 5000,
      theme: { background: "#0c0e11", foreground: "#e9ecf0" },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(element);
    const release = adoptStyles(element);
    terminal.current = term;
    term.onData((text) => current.current?.type(text));
    term.onBinary((text) =>
      current.current?.typeBytes(
        Uint8Array.from(text, (character) => character.charCodeAt(0)),
      ),
    );
    term.onResize(({ cols, rows }) => current.current?.resize(cols, rows));
    term.attachCustomKeyEventHandler((event) => {
      if (event.type !== "keydown" || !(event.ctrlKey || event.metaKey))
        return true;
      const key = event.key.toLowerCase();
      // The browser pastes and copies; Ctrl+C with nothing selected still stops the running command.
      if (key === "v") return false;
      if (key === "c" && term.hasSelection()) {
        void navigator.clipboard?.writeText(term.getSelection()).then(
          () => term.clearSelection(),
          () => {},
        );
        event.preventDefault();
        return false;
      }
      return true;
    });
    const resized = new ResizeObserver(() => {
      if (element.clientWidth > 0 && element.clientHeight > 0) fit.fit();
    });
    resized.observe(element);
    return () => {
      resized.disconnect();
      release();
      term.dispose();
      terminal.current = null;
    };
  }, []);
  useEffect(() => {
    const term = terminal.current;
    if (!term || !client) {
      setState("opening");
      return;
    }
    client.output = (bytes, shown) => term.write(bytes, shown);
    client.state = setState;
    client.finishing = setFinishing;
    if (wantFinish.current !== null && finishAllowed)
      client.letFinish(true, wantFinish.current);
    // A new channel is a new shell: what the last one showed stays above it.
    if (term.buffer.active.length > 1 && term.buffer.active.cursorY > 0)
      term.write("\r\n");
    client.start(term.cols, term.rows);
    return () => {
      client.output = (_, shown) => shown();
      client.state = () => {};
      client.finishing = () => {};
    };
    // The permission is read when a channel starts; a change reaches the next one.
  }, [client]);
  useEffect(() => {
    if (!hidden) terminal.current?.focus();
  }, [hidden, client]);
  // `exit` means done with it. Anything else that ended the shell stays to be read.
  const done = typeof state === "object" && state.exited === 0;
  const finish = useRef(onClose);
  finish.current = onClose;
  useEffect(() => {
    if (done) finish.current();
  }, [done]);
  const ended =
    typeof state === "object" || state === "failed" || state === "closed";
  const running = state === "started" || state === "resumed";
  const chooseFinish = (minutes: number | null) => {
    wantFinish.current = minutes;
    client?.letFinish(minutes !== null, minutes ?? 30);
  };
  return (
    <section
      ref={panel}
      className="terminal-panel"
      aria-label="Terminal"
      hidden={hidden}
      // Escape and Tab belong to the shell here. Shift+Escape still stops control.
      onKeyDown={(event) => event.stopPropagation()}
    >
      <header>
        <strong>Terminal</strong>
        <span role="status">
          {state === "opening"
            ? "Opening…"
            : state === "waiting"
              ? "Waiting until the computer is unlocked"
              : state === "started"
                ? "PowerShell"
                : state === "resumed"
                  ? "PowerShell, taken up again. It ran on while you were away."
                  : state === "failed"
                    ? "The terminal could not start."
                    : state === "closed"
                      ? "The terminal is closed."
                      : `The shell ended (${state.exited}).`}
        </span>
        {finishAllowed && running && (
          <label
            className="terminal-finish"
            title="If the connection ends, what runs now goes on until it ends or the time passes. Nothing can be typed meanwhile."
          >
            <span>Let it finish</span>
            <select
              aria-label="Let it finish if the connection ends"
              value={finishing?.on ? String(finishing.minutes) : ""}
              onChange={(event) =>
                chooseFinish(
                  event.target.value ? Number(event.target.value) : null,
                )
              }
            >
              <option value="">Off</option>
              {FINISH_MINUTES.map((minutes) => (
                <option key={minutes} value={minutes}>
                  Up to {minutesLabel(minutes)}
                </option>
              ))}
            </select>
          </label>
        )}
        <button
          type="button"
          className="secondary"
          title="Open another device in its network"
          aria-expanded={ssh}
          disabled={state !== "started"}
          onClick={() => setSsh(!ssh)}
        >
          SSH
        </button>
        <button
          type="button"
          className="secondary"
          title="Back to the desktop. The terminal keeps running."
          onClick={onShowDesktop}
        >
          Hide
        </button>
        <button
          type="button"
          className="secondary"
          title="End the terminal and what runs in it"
          onClick={onClose}
        >
          Close
        </button>
        {ssh && state === "started" && (
          <SshForm
            machineId={machineId}
            onRun={(command) => {
              setSsh(false);
              // Escape empties a line somebody began to type.
              client?.type(`\x1b${command}\r`);
              terminal.current?.focus();
            }}
          />
        )}
      </header>
      <div className="terminal-screen" ref={host} />
      <div className="terminal-keys" role="toolbar" aria-label="Terminal keys">
        {ended && state !== "closed" ? (
          <button
            type="button"
            onClick={() => {
              const term = terminal.current;
              if (!term) return;
              setState("opening");
              client?.start(term.cols, term.rows);
              term.focus();
            }}
          >
            Start again
          </button>
        ) : (
          KEYS.map(([label, keys, name]) => (
            <button
              key={label}
              type="button"
              aria-label={name}
              // The keyboard stays up on a phone.
              onPointerDown={(event) => event.preventDefault()}
              onClick={() => {
                client?.type(keys);
                terminal.current?.focus();
              }}
            >
              {label}
            </button>
          ))
        )}
      </div>
    </section>
  );
}
