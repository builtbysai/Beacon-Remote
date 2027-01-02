import { useEffect, useRef, useState } from "react";
import { type PagePort } from "./page-port.js";
import { validTarget } from "./port-tunnels.js";
import { CTRL_ALT_DEL, scanCode } from "./rdp-keys.js";
import { RdpSocket, fingerprint, routed } from "./rdp-socket.js";
import { remembered } from "./remembered.js";

type Target = { host: string; port: number; user: string };
const name = ({ host, port }: { host: string; port: number }) =>
  port === 3389 ? host : `${host}:${port}`;
const targets = remembered(
  "rdp",
  (one): one is Target => {
    const { host, port, user } = (one ?? {}) as Record<string, unknown>;
    return (
      typeof host === "string" &&
      typeof port === "number" &&
      typeof user === "string" &&
      user.length <= 256 &&
      validTarget(host, port)
    );
  },
  name,
);
/** The certificates a person said are right, by computer and device, in this browser only. */
const KNOWN = "beacon-rdp-certificates";
const knownCertificates = (): Record<string, string> => {
  try {
    const kept = JSON.parse(localStorage.getItem(KNOWN) ?? "{}") as unknown;
    return kept && typeof kept === "object"
      ? (kept as Record<string, string>)
      : {};
  } catch {
    return {};
  }
};
const keepCertificate = (place: string, print: string) => {
  try {
    localStorage.setItem(
      KNOWN,
      JSON.stringify({ ...knownCertificates(), [place]: print }),
    );
  } catch {
    // Asked again next time.
  }
};
const destination = (host: string, port: number) =>
  host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`;

type Rdp = typeof import("@devolutions/iron-remote-desktop-rdp");
type Session = Awaited<
  ReturnType<InstanceType<Rdp["Backend"]["SessionBuilder"]>["connect"]>
>;
let loading: Promise<Rdp> | null = null;
/** The Remote Desktop client is large: loaded the first time it is opened. */
const load = () =>
  (loading ??= import("@devolutions/iron-remote-desktop-rdp").then(
    async (rdp) => {
      await rdp.init("warn");
      return rdp;
    },
  ));

/** ADR 0129: the desktop of another computer in this computer's network, by Remote Desktop, in this page. */
export default function RdpPanel({
  machineId,
  ready,
  connect,
  onClose,
}: {
  machineId: string;
  /** The computer's side of the tunnel is there. */
  ready: boolean;
  connect: (host: string, port: number, rdp: true) => PagePort;
  onClose: () => void;
}) {
  const [known, setKnown] = useState(() => targets.list(machineId));
  const [host, setHost] = useState("");
  const [port, setPort] = useState("3389");
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [target, setTarget] = useState<Target | null>(null);
  const [status, setStatus] = useState("");
  const [shown, setShown] = useState(false);
  const [asking, setAsking] = useState<{
    print: string;
    changed: boolean;
    answer: (yes: boolean) => void;
  } | null>(null);
  const screen = useRef<HTMLCanvasElement>(null);
  const session = useRef<{ rdp: Rdp; session: Session } | null>(null);
  // Never kept: it goes to the device once, inside the encrypted sign-in.
  const secret = useRef("");
  const typed = { host: host.trim(), port: Number(port) };
  const valid = validTarget(typed.host, typed.port) && user.trim() !== "";

  useEffect(() => {
    const canvas = screen.current;
    if (!target || !ready || !canvas) return;
    let over = false;
    const place = `${machineId} ${destination(target.host, target.port)}`;
    setStatus("Connecting…");
    const route = routed(
      () =>
        new RdpSocket(
          route.url,
          connect(target.host, target.port, true),
          async (certificate) => {
            // The computer said what went wrong; the client says it in words.
            if (!certificate) return true;
            const print = await fingerprint(certificate);
            const before = knownCertificates()[place];
            if (before === print) return true;
            const yes = await new Promise<boolean>((answer) =>
              setAsking({ print, changed: before !== undefined, answer }),
            );
            setAsking(null);
            if (yes) keepCertificate(place, print);
            return yes && !over;
          },
        ),
    );
    void (async () => {
      try {
        const rdp = await load();
        if (over) return;
        const [user, domain] = target.user.includes("\\")
          ? [target.user.split("\\")[1]!, target.user.split("\\")[0]!]
          : [target.user, ""];
        const started = await new rdp.Backend.SessionBuilder()
          .destination(destination(target.host, target.port))
          .proxyAddress(route.url)
          .authToken("beacon")
          .renderCanvas(canvas)
          .desktopSize(new rdp.Backend.DesktopSize(1280, 800))
          .extension(rdp.clientName("Beacon Remote"))
          .extension(
            rdp.credentialsCallback(() => {
              const password = secret.current;
              secret.current = "";
              return { username: user, password, domain };
            }),
          )
          .connect();
        if (over) return started.shutdown();
        session.current = { rdp, session: started };
        setShown(true);
        setStatus("");
        canvas.focus();
        const ended = await started.run();
        if (!over) setStatus(ended.reason() || "Ended.");
      } catch (failure) {
        if (!over)
          setStatus(
            failure instanceof Error && failure.message
              ? failure.message
              : `Could not connect to ${name(target)}.`,
          );
      } finally {
        secret.current = "";
        route.done();
        if (!over) {
          session.current = null;
          setShown(false);
          setAsking(null);
          setTarget(null);
        }
      }
    })();
    return () => {
      over = true;
      secret.current = "";
      session.current?.session.shutdown();
      session.current = null;
      route.done();
    };
  }, [target, ready, connect, machineId]);

  const send = (events: (rdp: Rdp) => unknown[]) => {
    const live = session.current;
    if (!live) return;
    const transaction = new live.rdp.Backend.InputTransaction();
    for (const event of events(live.rdp)) transaction.addEvent(event as never);
    live.session.applyInputs(transaction);
  };
  const at = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = event.currentTarget;
    const box = canvas.getBoundingClientRect();
    return [
      Math.round(((event.clientX - box.left) / box.width) * canvas.width),
      Math.round(((event.clientY - box.top) / box.height) * canvas.height),
    ] as const;
  };
  const key = (event: React.KeyboardEvent, down: boolean) => {
    event.preventDefault();
    event.stopPropagation();
    const code = scanCode(event.code);
    send(({ Backend: { DeviceEvent } }) =>
      code !== null
        ? [down ? DeviceEvent.keyPressed(code) : DeviceEvent.keyReleased(code)]
        : event.key.length === 1
          ? [
              down
                ? DeviceEvent.unicodePressed(event.key)
                : DeviceEvent.unicodeReleased(event.key),
            ]
          : [],
    );
  };

  const open = (next: Target) => {
    setKnown(targets.remember(machineId, next));
    secret.current = password;
    setPassword("");
    setTarget(next);
  };
  return (
    <section
      className="terminal-panel vnc-panel"
      aria-label="Remote Desktop"
      onKeyDown={(event) => event.stopPropagation()}
    >
      <header>
        <strong>Remote Desktop</strong>
        <span role="status">{status || (target && name(target))}</span>
        {shown && (
          <button
            type="button"
            className="secondary"
            onClick={() =>
              send(({ Backend: { DeviceEvent } }) => [
                ...CTRL_ALT_DEL.map((code) => DeviceEvent.keyPressed(code)),
                ...CTRL_ALT_DEL.map((code) => DeviceEvent.keyReleased(code)),
              ])
            }
          >
            Ctrl+Alt+Del
          </button>
        )}
        {target && (
          <button
            type="button"
            className="secondary"
            onClick={() => setTarget(null)}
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
                    <button
                      type="button"
                      onClick={() => {
                        setHost(one.host);
                        setPort(String(one.port));
                        setUser(one.user);
                      }}
                    >
                      {name(one)}, {one.user}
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
                if (valid) open({ ...typed, user: user.trim() });
              }}
            >
              <label>
                Computer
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
              <label>
                User
                <input
                  value={user}
                  onChange={(event) => setUser(event.target.value)}
                  maxLength={256}
                  spellCheck={false}
                  autoCapitalize="none"
                  autoComplete="off"
                  placeholder="Name, or DOMAIN\name"
                />
              </label>
              <label>
                Password
                <input
                  type="password"
                  value={password}
                  autoComplete="off"
                  onChange={(event) => setPassword(event.target.value)}
                />
              </label>
              <button type="submit" disabled={!valid}>
                Connect
              </button>
            </form>
          </div>
        )}
        {asking && (
          <div className="ssh-form">
            <form
              onSubmit={(event) => {
                event.preventDefault();
                asking.answer(true);
              }}
            >
              <p>
                {asking.changed
                  ? "It shows another certificate than last time. Go on only if you know why, such as a reinstall: "
                  : "Its certificate: "}
                <code>{asking.print}</code>
              </p>
              <button type="submit">It is the right computer</button>
              <button
                type="button"
                className="secondary"
                onClick={() => asking.answer(false)}
              >
                Stop
              </button>
            </form>
          </div>
        )}
      </header>
      <div className="vnc-screen">
        <canvas
          ref={screen}
          className="rdp-screen"
          tabIndex={0}
          hidden={!shown}
          aria-label="The other computer's desktop"
          onContextMenu={(event) => event.preventDefault()}
          onPointerMove={(event) => {
            const [x, y] = at(event);
            send(({ Backend: { DeviceEvent } }) => [
              DeviceEvent.mouseMove(x, y),
            ]);
          }}
          onPointerDown={(event) => {
            event.currentTarget.focus();
            event.currentTarget.setPointerCapture(event.pointerId);
            const [x, y] = at(event);
            send(({ Backend: { DeviceEvent } }) => [
              DeviceEvent.mouseMove(x, y),
              DeviceEvent.mouseButtonPressed(event.button),
            ]);
          }}
          onPointerUp={(event) =>
            send(({ Backend: { DeviceEvent } }) => [
              DeviceEvent.mouseButtonReleased(event.button),
            ])
          }
          onWheel={(event) =>
            send(({ Backend: { DeviceEvent } }) => [
              DeviceEvent.wheelRotations(
                event.deltaY !== 0,
                -Math.round(event.deltaY || event.deltaX),
                event.deltaMode as never,
              ),
            ])
          }
          onKeyDown={(event) => key(event, true)}
          onKeyUp={(event) => key(event, false)}
          onBlur={() => session.current?.session.releaseAllInputs()}
        />
      </div>
    </section>
  );
}
