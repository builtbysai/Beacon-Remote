import { validTarget } from "./port-tunnels.js";

/** ADR 0113: another device that the computer's own SSH client opens, in the terminal. Never a password or a key. */
export type SshTarget = { user: string; host: string; port: number };
const KEPT = 5;
const key = (machineId: string) => `beacon-remote:ssh:${machineId}`;

/** What it may hold is typed into a shell: letters, digits and a few signs, and nothing that begins like an option. */
export function validSsh({ user, host, port }: SshTarget): boolean {
  return (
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

/** The devices used last over this computer, in this browser only. */
export function sshTargets(machineId: string): SshTarget[] {
  try {
    const kept: unknown = JSON.parse(
      localStorage.getItem(key(machineId)) ?? "[]",
    );
    if (!Array.isArray(kept)) return [];
    return kept
      .filter(
        (one): one is SshTarget =>
          typeof one?.user === "string" &&
          typeof one.host === "string" &&
          typeof one.port === "number" &&
          validSsh(one),
      )
      .slice(0, KEPT);
  } catch {
    return [];
  }
}

function keep(machineId: string, targets: SshTarget[]): SshTarget[] {
  try {
    localStorage.setItem(key(machineId), JSON.stringify(targets));
  } catch {
    // Storage full or blocked: it is typed again next time.
  }
  return targets;
}

const others = (machineId: string, target: SshTarget) =>
  sshTargets(machineId).filter((one) => sshName(one) !== sshName(target));

export const rememberSsh = (machineId: string, target: SshTarget) =>
  keep(machineId, [target, ...others(machineId, target)].slice(0, KEPT));

export const forgetSsh = (machineId: string, target: SshTarget) =>
  keep(machineId, others(machineId, target));
