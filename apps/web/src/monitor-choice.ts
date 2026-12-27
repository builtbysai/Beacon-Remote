import {
  ALL_DISPLAYS,
  canShowAllDisplays,
  type DisplayInfo,
} from "@beacon-remote/protocol";

/** The owner's monitors as the computer last described them (ADR 0068). */
export type MonitorState = {
  count: number;
  /** The monitor shown; equal to `count` while every monitor is shown at once. */
  index: number;
  /** Every monitor is shown at once. */
  all: boolean;
  /** The computer can show every monitor at once (older ones cannot, and end on a message they do not know). */
  canShowAll: boolean;
};

/** What the monitor button shows next: the next monitor, then every monitor at once (when offered), then the first. */
export function nextMonitor(state: MonitorState): number | "all" {
  if (state.all) return 0;
  const next = state.index + 1;
  if (next < state.count) return next;
  return state.canShowAll && state.count > 1 ? "all" : 0;
}

/** What the display button shows next: from the main display all of them at once (when offered), then each other one. */
export function nextDisplay(
  displays: readonly DisplayInfo[],
  shown: string | undefined,
): string {
  const main = displays.find((entry) => entry.primary) ?? displays[0]!;
  const round = [
    main.id,
    ...(canShowAllDisplays(displays) ? [ALL_DISPLAYS] : []),
    ...displays.filter((entry) => entry !== main).map((entry) => entry.id),
  ];
  return round[(round.indexOf(shown ?? main.id) + 1) % round.length]!;
}

/** The monitor button's words. */
export function monitorLabel(state: MonitorState): string {
  return state.all
    ? `All ${state.count} monitors`
    : `Monitor ${state.index + 1} of ${state.count}`;
}
