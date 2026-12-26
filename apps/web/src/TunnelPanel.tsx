import { useState } from "react";
import { validTarget, type Tunnel } from "./port-tunnels.js";

function status(tunnel: Tunnel, ready: boolean) {
  const target = `${tunnel.host}:${tunnel.port}`;
  if (tunnel.state === "opening")
    return "Opening Beacon Remote on this PC. Your browser may ask you to allow it.";
  if (tunnel.state === "slow")
    return "Beacon Remote on this PC has not answered yet. It must be installed here too, and your browser must be allowed to open it.";
  if (tunnel.state === "ended")
    return "Closed: Beacon Remote on this PC did not answer or was stopped.";
  if (!ready) return "Waiting for the computer.";
  if (tunnel.problem === "refused")
    return `The computer could not reach ${target}.`;
  if (tunnel.problem === "locked")
    return "The computer is locked. Unlock it to use the tunnel.";
  if (tunnel.problem === "too-many")
    return "Too many connections at once; one was turned away.";
  return "Open.";
}

/** ADR 0082: ports on this PC that lead to the computer or its network. */
export function TunnelPanel({
  tunnels,
  ready,
  onOpen,
  onCloseTunnel,
  onHide,
}: {
  tunnels: Tunnel[];
  /** The computer's side of the tunnels is there. */
  ready: boolean;
  onOpen: (host: string, port: number) => void;
  onCloseTunnel: (slot: number) => void;
  onHide: () => void;
}) {
  const [host, setHost] = useState("localhost");
  const [port, setPort] = useState("");
  const [copied, setCopied] = useState("");
  const windows = /Windows NT/.test(navigator.userAgent);
  const valid = validTarget(host.trim(), Number(port));
  return (
    <section className="tunnel-panel" aria-label="Tunnels">
      <header>
        <strong>Tunnels</strong>
        <button type="button" onClick={onHide}>
          Hide
        </button>
      </header>
      {windows ? (
        <>
          <p>
            Use a program on this PC with a port on the computer or on another
            device in its network. While a tunnel is open, every program and
            Windows user on this PC can use it; other devices cannot.
          </p>
          <form
            onSubmit={(event) => {
              event.preventDefault();
              if (!valid) return;
              onOpen(host.trim(), Number(port));
              setPort("");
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
                title="localhost is the computer itself; or a name or address in its network"
              />
            </label>
            <label>
              Port
              <input
                value={port}
                onChange={(event) =>
                  setPort(event.target.value.replace(/\D/g, "").slice(0, 5))
                }
                inputMode="numeric"
                size={6}
              />
            </label>
            <button type="submit" disabled={!valid}>
              Open tunnel
            </button>
          </form>
        </>
      ) : (
        <p>
          A tunnel needs Beacon Remote installed on the device in front of you.
          That works on a Windows PC.
        </p>
      )}
      <ul>
        {tunnels.map((tunnel) => {
          const local = tunnel.local ? `127.0.0.1:${tunnel.local}` : "";
          return (
            <li key={tunnel.slot}>
              <div>
                <strong>{local || "…"}</strong> → {tunnel.host}:{tunnel.port}
                <span role="status">{status(tunnel, ready)}</span>
              </div>
              {local && (
                <button
                  type="button"
                  onClick={() =>
                    void navigator.clipboard?.writeText(local).then(
                      () => setCopied(local),
                      () => {},
                    )
                  }
                >
                  {copied === local ? "Copied" : "Copy"}
                </button>
              )}
              <button
                type="button"
                onClick={() => onCloseTunnel(tunnel.slot)}
                aria-label={`Close the tunnel to ${tunnel.host}:${tunnel.port}`}
              >
                Close
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
