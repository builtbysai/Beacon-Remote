import { useState } from "react";
import {
  forgetSsh,
  rememberSsh,
  sshCommand,
  sshName,
  type SshTarget,
  sshTargets,
  validSsh,
} from "./ssh-targets.js";

/** ADR 0113: which device in the computer's network to open with SSH. */
export function SshForm({
  machineId,
  onRun,
}: {
  machineId: string;
  onRun: (command: string) => void;
}) {
  const [known, setKnown] = useState(() => sshTargets(machineId));
  const [user, setUser] = useState("");
  const [host, setHost] = useState("");
  const [port, setPort] = useState("22");
  const typed = { user: user.trim(), host: host.trim(), port: Number(port) };
  const open = (target: SshTarget) => {
    setKnown(rememberSsh(machineId, target));
    onRun(sshCommand(target));
  };
  return (
    <div className="ssh-form">
      {known.length > 0 && (
        <ul>
          {known.map((target) => (
            <li key={sshName(target)}>
              <button type="button" onClick={() => open(target)}>
                {sshName(target)}
              </button>
              <button
                type="button"
                aria-label={`Forget ${sshName(target)}`}
                onClick={() => setKnown(forgetSsh(machineId, target))}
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
          if (validSsh(typed)) open(typed);
        }}
      >
        <label>
          User
          <input
            value={user}
            onChange={(event) => setUser(event.target.value)}
            maxLength={64}
            spellCheck={false}
            autoCapitalize="none"
            autoComplete="off"
            autoFocus={known.length === 0}
          />
        </label>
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
        <button type="submit" disabled={!validSsh(typed)}>
          Connect
        </button>
      </form>
    </div>
  );
}
