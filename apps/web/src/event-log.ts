// Writes down what happens, in order (ADR 0089): every button, every request and every message of a connection by its
// name, and what came of it. Never what is typed, shown, copied or sent: messages leave only their type and a few plain
// values, keys and pointer moves only a count, and buttons inside [data-private] only where they are.
type Entry = {
  at: number;
  last: number;
  name: string;
  detail: string;
  times: number;
};

const visit = Array.from(crypto.getRandomValues(new Uint8Array(12)), (byte) =>
  (byte % 36).toString(36),
).join("");
let waiting: Entry[] = [];
let sending = false;
let timer: number | undefined;
const MOST_WAITING = 1000;
/** The same thing again within this time only counts up, so moving the pointer is one line. */
const SAME_WITHIN = 2000;
/** Things that go on all the time (pictures, moves, signs of life) are one line each time the log is sent. */
const CONSTANT = /( data$| move_| latency_p[io]ng$| keep_alive$| pong$)/;

export function logEvent(name: string, detail = "") {
  const now = Date.now();
  const within = CONSTANT.test(name) ? Infinity : SAME_WITHIN;
  for (let index = waiting.length - 1; index >= 0; index--) {
    const entry = waiting[index]!;
    if (entry.name === name && entry.detail === detail) {
      if (now - entry.last > within) break;
      entry.times++;
      entry.last = now;
      return;
    }
  }
  if (waiting.length < MOST_WAITING)
    waiting.push({
      at: now,
      last: now,
      name: name.slice(0, 60),
      detail: detail.slice(0, 160),
      times: 1,
    });
}

/** Values that say how something went. Anything else in a message is left out. */
const TELLING = new Set([
  "accepted",
  "allowed",
  "attempt",
  "count",
  "enabled",
  "error",
  "granted",
  "height",
  "index",
  "kind",
  "mode",
  "monitor",
  "monitors",
  "ok",
  "on",
  "reason",
  "state",
  "status",
  "width",
]);
/** A message by its type and those values. Text counts only when it is one plain word of the protocol. */
export function describeMessage(data: unknown): {
  type: string;
  detail: string;
} {
  if (typeof data !== "string") return { type: "data", detail: "" };
  // Long ones carry content (a picture on the clipboard, for example): not worth reading twice.
  if (data.length > 4000) return { type: "long text", detail: "" };
  try {
    let message = JSON.parse(data) as Record<string, unknown>;
    if (!message || typeof message !== "object")
      return { type: "text", detail: "" };
    // Mouse, keys and commands to the computer travel in an envelope.
    if (message.input && typeof message.input === "object")
      message = message.input as Record<string, unknown>;
    const type = message.type ?? message.t;
    const detail = Object.entries(message)
      .filter(
        ([key, value]) =>
          TELLING.has(key) &&
          (typeof value === "boolean" ||
            typeof value === "number" ||
            (typeof value === "string" &&
              /^[a-z][a-z0-9-]{0,30}$/.test(value))),
      )
      .map(([key, value]) => `${key}=${String(value)}`)
      .join(" ");
    return {
      type:
        typeof type === "string" && /^[a-z][a-z0-9_-]{0,40}$/.test(type)
          ? type
          : "text",
      detail,
    };
  } catch {
    return { type: "text", detail: "" };
  }
}

/** Follows a socket or channel: open, close, and each message both ways. */
function follow(line: WebSocket | RTCDataChannel, name: string) {
  const note = (way: string, data: unknown) => {
    const { type, detail } = describeMessage(data);
    logEvent(`${name} ${way} ${type}`, detail);
  };
  line.addEventListener("open", () => logEvent(`${name} open`));
  line.addEventListener("close", () => logEvent(`${name} closed`));
  line.addEventListener("message", (event) =>
    note("in", (event as MessageEvent<unknown>).data),
  );
  const send = line.send.bind(line) as (data: never) => void;
  line.send = (data: unknown) => {
    note("out", data);
    send(data as never);
  };
}
export function logSocket(socket: WebSocket): WebSocket {
  follow(socket, "server");
  return socket;
}
export function logPeer(peer: RTCPeerConnection): RTCPeerConnection {
  logEvent("connection new");
  peer.addEventListener("connectionstatechange", () =>
    logEvent("connection", peer.connectionState),
  );
  peer.addEventListener("track", (event) => {
    const { track } = event;
    logEvent(`${track.kind} track`);
    for (const change of ["mute", "unmute", "ended"])
      track.addEventListener(change, () => logEvent(`${track.kind} ${change}`));
  });
  peer.addEventListener("datachannel", ({ channel }) =>
    follow(channel, channel.label.replace(/[^a-z0-9-]/gi, "").slice(0, 30)),
  );
  return peer;
}

function pressed(event: Event) {
  const from = event.target instanceof Element ? event.target : null;
  const control = from?.closest(
    "button,a,select,summary,[role=switch],input[type=checkbox],input[type=radio]",
  );
  if (!control) return;
  const hidden = control.closest("[data-private]");
  const label = hidden
    ? `in ${hidden.getAttribute("data-private")}`
    : (control.getAttribute("aria-label") ??
      control.closest("label")?.textContent ??
      control.textContent ??
      "");
  const on =
    control instanceof HTMLInputElement
      ? control.checked
      : (control.getAttribute("aria-checked") ??
        control.getAttribute("aria-pressed"));
  logEvent(
    "press",
    label.trim().replace(/\s+/g, " ").slice(0, 60) +
      (on === null ? "" : ` (was ${String(on)})`),
  );
}

async function flush(leaving = false) {
  if (sending || !waiting.length) return;
  const now = Date.now();
  const events = waiting.slice(0, 200);
  sending = true;
  waiting = waiting.slice(events.length);
  try {
    const response = await fetch("/api/events", {
      method: "POST",
      credentials: "same-origin",
      keepalive: leaving,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        visit,
        events: events.map(({ at, name, detail, times }) => ({
          ago: Math.min(3_600_000, Math.max(0, now - at)),
          name,
          detail,
          times,
        })),
      }),
    });
    // Signed out: nothing more is sent until somebody signs in again.
    if (response.status === 401) stopEventLog();
  } catch {
    // No network: these are lost, the next ones may not be.
  } finally {
    sending = false;
  }
}

/** Listens from the start; what happened before signing in is sent once somebody is signed in. */
export function watchEvents() {
  document.addEventListener("click", pressed, true);
  window.addEventListener("hashchange", () =>
    logEvent("page", window.location.hash.replace(/^#/, "").split(/[=/?]/)[0]),
  );
  for (const change of ["online", "offline"])
    window.addEventListener(change, () => logEvent(change));
  document.addEventListener("visibilitychange", () => {
    logEvent("page", document.visibilityState);
    if (document.visibilityState === "hidden" && timer !== undefined)
      void flush(true);
  });
}
export function startEventLog() {
  if (timer !== undefined) return;
  timer = window.setInterval(() => void flush(), 5000);
}
function stopEventLog() {
  window.clearInterval(timer);
  timer = undefined;
}
