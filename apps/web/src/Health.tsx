import type { Machine } from "@beacon-remote/protocol";

const GB = 1024 ** 3;
/** "2.7 GB", "13 GB", "1.8 TB": as much as anyone reads. */
export function size(bytes: number) {
  const gb = bytes / GB;
  // Rounded down: a full drive must not look roomier than it is.
  const short = (value: number) =>
    value < 10
      ? String(Math.floor(value * 10) / 10)
      : String(Math.floor(value));
  return gb >= 1024 ? `${short(gb / 1024)} TB` : `${short(gb)} GB`;
}

function Row({
  label,
  value,
  used,
  low = false,
}: {
  label: string;
  value: string;
  /** 0 to 1; left out, there is no bar. */
  used?: number;
  low?: boolean;
}) {
  return (
    <div className="health-row" data-low={low || undefined}>
      <dt>{label}</dt>
      <dd>{value}</dd>
      {used !== undefined && (
        <span className="health-bar" aria-hidden="true">
          <span style={{ transform: `scaleX(${Math.min(1, used)})` }} />
        </span>
      )}
    </div>
  );
}

/** How a computer is doing (ADR 0101). While it is off, only its drives still say something. */
export function Health({ machine, live }: { machine: Machine; live: boolean }) {
  const { health, lowDrives = [] } = machine;
  if (!health || (!live && !health.drives.length)) return null;
  const { cpu, memory, drives, graphics } = health;
  return (
    <dl className="health" aria-label="Health">
      {live && cpu !== null && (
        <Row label="Processor" value={`${cpu}%`} used={cpu / 100} />
      )}
      {live && (
        <Row
          label="Memory"
          value={`${size(memory.used)} of ${Math.round(memory.total / GB)} GB`}
          used={memory.used / memory.total}
        />
      )}
      {drives.map(({ name, free, total }) => (
        <Row
          key={name}
          label={
            lowDrives.includes(name)
              ? `Drive ${name} almost full`
              : `Drive ${name}`
          }
          value={`${size(free)} free`}
          used={total ? 1 - free / total : 0}
          low={lowDrives.includes(name)}
        />
      ))}
      {live && graphics !== null && (
        <Row label="Graphics card" value={`${graphics} °C`} />
      )}
    </dl>
  );
}
