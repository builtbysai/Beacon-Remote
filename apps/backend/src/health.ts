// How a computer is doing (ADR 0101): which drives are nearly full, and since when its owner knows.
import type { PoolClient } from "pg";
import type { MachineHealth } from "../../../packages/protocol/src/index.js";

const GB = 1024 ** 3;
/** Nearly full: less than a tenth free, and less than 20 GB, so that a very large drive is not called full early. */
const nearlyFull = (total: number) => Math.min(total / 10, 20 * GB);
/** Too small to hold anyone's files: a recovery or firmware partition with a letter. */
const TINY = 4 * GB;

/** The nearly full drives after this report, and those that were not nearly full before it. */
export function lowDrives(known: string[], health: MachineHealth) {
  const low = new Set(known);
  const news: { drive: string; free: number }[] = [];
  for (const { name, free, total } of health.drives) {
    if (total < TINY) continue;
    const limit = nearlyFull(total);
    if (free < limit) {
      if (!low.has(name)) news.push({ drive: name, free });
      low.add(name);
      // A little over the limit is still the same news: it must not come and go with every download.
    } else if (free > limit * 1.25) low.delete(name);
  }
  return { low: [...low].sort(), news };
}

export const space = (bytes: number) =>
  bytes >= 10 * GB
    ? `${Math.floor(bytes / GB)} GB`
    : `${(Math.floor((bytes / GB) * 10) / 10).toFixed(1)} GB`;

/** Keeps the report and answers what its owner has not been told yet. The caller holds the computer's row. */
export async function keepHealth(
  client: PoolClient,
  machineId: string,
  health: MachineHealth,
) {
  const row = (
    await client.query<{
      account_id: string;
      name: string;
      low_drives: string[];
    }>(
      "SELECT account_id,name,low_drives FROM machines WHERE id=$1 AND support_link_id IS NULL",
      [machineId],
    )
  ).rows[0];
  if (!row) return null;
  const { low, news } = lowDrives(row.low_drives, health);
  await client.query(
    "UPDATE machines SET health=$2::jsonb,low_drives=$3 WHERE id=$1",
    [machineId, JSON.stringify(health), low],
  );
  return news.length
    ? {
        account: row.account_id,
        detail: [
          row.name,
          news
            .map(({ drive, free }) => `${drive} has ${space(free)} left`)
            .join(", "),
        ],
      }
    : null;
}
