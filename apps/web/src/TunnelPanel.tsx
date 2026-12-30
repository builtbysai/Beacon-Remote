import { useState } from "react";
import { ViewerPanel } from "./ViewerPanels.js";
import {
  canTunnel,
  isAndroid,
  pageAt,
  validTarget,
  type Tunnel,
} from "./port-tunnels.js";

function status(tunnel: Tunnel, ready: boolean) {
  const target = `${tunnel.host}:${tunnel.port}`;
  if (tunnel.state === "opening")
    return "Opening Beacon Remote. Allow it if your browser asks.";
  if (tunnel.state === "slow")
    return "No answer yet. Beacon Remote must be installed on this device too.";
  if (tunnel.state === "ended")
    return "Beacon Remote on this device did not answer.";
  if (tunnel.state === "closed") return "Closed on this device.";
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
  const able = canTunnel();
  const valid = validTarget(host.trim(), Number(port));
  return (
    <ViewerPanel title="Tunnels" onClose={onHide}>
      <div className="tunnel-panel">
        {able ? (
          <>
            <p>
              Reach a port on the computer’s network.{" "}
              {isAndroid()
                ? "While this page is in view, any app on this device can use it."
                : "While it’s open, anyone using this device can use it."}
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
          <p>Tunnels need Beacon Remote on this device: Windows or Android.</p>
        )}
        {tunnels.length > 0 && (
          <ul>
            {tunnels.map((tunnel) => {
              const local = tunnel.local ? `127.0.0.1:${tunnel.local}` : "";
              const page = pageAt(tunnel);
              return (
                <li key={tunnel.slot}>
                  <div>
                    <strong>{local || "…"}</strong> → {tunnel.host}:
                    {tunnel.port}
                    <span role="status">{status(tunnel, ready)}</span>
                  </div>
                  {page && (
                    <a
                      href={page}
                      target={isAndroid() ? undefined : "_blank"}
                      rel="noopener noreferrer"
                    >
                      Open page
                    </a>
                  )}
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
        )}
      </div>
    </ViewerPanel>
  );
}
