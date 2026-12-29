/** The last few devices reached through a computer, kept in this browser only. Never a password or a key. */
const KEPT = 5;

export function remembered<Target>(
  kind: string,
  /** What was stored is not trusted: this looks at it again. */
  valid: (one: unknown) => one is Target,
  name: (target: Target) => string,
) {
  const key = (machineId: string) => `beacon-remote:${kind}:${machineId}`;
  const list = (machineId: string): Target[] => {
    try {
      const kept: unknown = JSON.parse(
        localStorage.getItem(key(machineId)) ?? "[]",
      );
      return Array.isArray(kept) ? kept.filter(valid).slice(0, KEPT) : [];
    } catch {
      return [];
    }
  };
  const others = (machineId: string, target: Target) =>
    list(machineId).filter((one) => name(one) !== name(target));
  const keep = (machineId: string, targets: Target[]) => {
    try {
      localStorage.setItem(key(machineId), JSON.stringify(targets));
    } catch {
      // Storage full or blocked: it is typed again next time.
    }
    return targets;
  };
  return {
    list,
    remember: (machineId: string, target: Target) =>
      keep(machineId, [target, ...others(machineId, target)].slice(0, KEPT)),
    forget: (machineId: string, target: Target) =>
      keep(machineId, others(machineId, target)),
  };
}
