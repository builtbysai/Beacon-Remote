import { validTarget } from "./port-tunnels.js";
import { remembered } from "./remembered.js";

/** ADR 0113: another device that the computer's own SSH client opens, in the terminal. */
export type SshTarget = { user: string; host: string; port: number };

/** What it may hold is typed into a shell: letters, digits and a few signs, and nothing that begins like an option. */
export function validSsh(one: unknown): one is SshTarget {
  const { user, host, port } = (one ?? {}) as Record<string, unknown>;
  return (
    typeof user === "string" &&
    typeof host === "string" &&
    typeof port === "number" &&
    /^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}$/.test(user) &&
    /^[A-Za-z0-9:]/.test(host) &&
    validTarget(host, port)
  );
}

export function sshCommand(target: SshTarget): string {
  if (!validSsh(target)) throw new Error("Not an SSH address");
  return `ssh -p ${target.port} ${target.user}@${target.host}`;
}

export const sshName = ({ user, host, port }: SshTarget) =>
  `${user}@${host}${port === 22 ? "" : `:${port}`}`;

export const sshTargets = remembered("ssh", validSsh, sshName);
