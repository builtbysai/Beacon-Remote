import { useEffect, useState } from "react";
import { api } from "./api.js";

type Alerts = {
  security: boolean;
  devices: boolean;
  people: boolean;
  prompts: boolean;
  /** Whole hours on this browser's clock. */
  quiet: { from: number; to: number } | null;
};

const KINDS = [
  ["security", "Account security"],
  ["devices", "Devices added, offline, back or almost full"],
  ["people", "Someone connects to a device"],
  ["prompts", "Windows asks for permission on a computer"],
] as const;

const HOURS = Array.from({ length: 24 }, (_, hour) =>
  new Date(2026, 0, 1, hour).toLocaleTimeString([], {
    hour: "numeric",
    minute: "2-digit",
  }),
);

/** What this phone shows as notifications (ADR 0094). Chosen here, by the account's owner, never on the phone. */
export function PhoneAlerts({ machineId }: { machineId: string }) {
  const [alerts, setAlerts] = useState<Alerts | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    setAlerts(null);
    api<Alerts>(`machines/${machineId}/alerts`)
      .then((found) => live && setAlerts(found))
      .catch(() => live && setFailed(true));
    return () => {
      live = false;
    };
  }, [machineId]);
  async function save(change: Partial<Alerts>) {
    if (!alerts) return;
    const next = { ...alerts, ...change };
    setAlerts(next);
    setFailed(false);
    try {
      await api(`machines/${machineId}/alerts`, next);
    } catch {
      setAlerts(alerts);
      setFailed(true);
    }
  }
  if (!alerts && !failed) return null;
  const any = alerts && KINDS.some(([kind]) => alerts[kind]);
  return (
    <section className="phone-alerts">
      <h3>Alerts on this phone</h3>
      {alerts &&
        KINDS.map(([kind, label]) => (
          <label key={kind} className="check-line">
            <input
              type="checkbox"
              checked={alerts[kind]}
              onChange={(event) => void save({ [kind]: event.target.checked })}
            />
            {label}
          </label>
        ))}
      {any && (
        <div className="quiet-hours">
          <label>
            <span>Quiet from</span>
            <select
              value={alerts.quiet?.from ?? ""}
              onChange={({ target }) => {
                if (!target.value) return void save({ quiet: null });
                const from = Number(target.value);
                const to = alerts.quiet?.to ?? 7;
                void save({
                  quiet: { from, to: to === from ? (from + 1) % 24 : to },
                });
              }}
            >
              <option value="">Never</option>
              {HOURS.map((name, hour) => (
                <option key={hour} value={hour}>
                  {name}
                </option>
              ))}
            </select>
          </label>
          {alerts.quiet && (
            <label>
              <span>to</span>
              <select
                value={alerts.quiet.to}
                onChange={({ target }) =>
                  void save({
                    quiet: {
                      from: alerts.quiet!.from,
                      to: Number(target.value),
                    },
                  })
                }
              >
                {HOURS.map(
                  (name, hour) =>
                    hour !== alerts.quiet!.from && (
                      <option key={hour} value={hour}>
                        {name}
                      </option>
                    ),
                )}
              </select>
            </label>
          )}
        </div>
      )}
      {alerts?.quiet && any && (
        <p className="note">
          Security alerts still come. The rest waits until then.
        </p>
      )}
      {failed && (
        <p role="alert" className="error">
          That did not work. Please try again.
        </p>
      )}
    </section>
  );
}
