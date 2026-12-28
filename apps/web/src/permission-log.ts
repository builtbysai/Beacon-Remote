import type { SessionPermission } from "@beacon-remote/protocol";
import { permissionNames } from "./permission-requests.js";

// A short record, in this browser only, of what the device allowed or refused during one session.
export type PermissionLogEntry = {
  at: number;
  scope: string;
  outcome: "approved" | "denied" | "cancelled" | "expired";
};

const words: Record<PermissionLogEntry["outcome"], string> = {
  approved: "allowed",
  denied: "declined",
  cancelled: "cancelled",
  expired: "no answer",
};

export function permissionLogLine(
  entry: PermissionLogEntry,
  clock = (at: number) =>
    new Date(at).toLocaleTimeString([], { timeStyle: "short" }),
): string {
  const name = permissionNames[entry.scope as SessionPermission] ?? entry.scope;
  return `${clock(entry.at)} ${name}: ${words[entry.outcome]}`;
}

export function addPermissionLog(
  log: PermissionLogEntry[],
  entry: PermissionLogEntry,
  limit = 50,
): PermissionLogEntry[] {
  return [...log, entry].slice(-limit);
}
