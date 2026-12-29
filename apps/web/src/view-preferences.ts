/**
 * Harmless per-computer viewer choices (review R23): how the picture is scaled and how touch drives the pointer.
 * Kept in this browser only. Never permissions, grants, trust exceptions, microphone or recording state.
 */
import { canShowAllDisplays } from "@beacon-remote/protocol";

export type ViewScale = "fit" | "actual" | "150" | "200";
const SCALES: readonly ViewScale[] = ["fit", "actual", "150", "200"];
export type ViewPreferences = {
  scale?: ViewScale;
  touch?: "trackpad" | "direct";
  /** With several displays: all of them in one picture, or one at a time. */
  displays?: "all" | "one";
  /** Which one that was, on a computer whose displays are numbered. */
  display?: number;
};

const key = (machineId: string) => `beacon-remote:view:${machineId}`;

export function readViewPreferences(
  machineId: string | undefined,
): ViewPreferences {
  if (!machineId) return {};
  try {
    const raw: unknown = JSON.parse(
      localStorage.getItem(key(machineId)) ?? "{}",
    );
    if (!raw || typeof raw !== "object") return {};
    const value = raw as Record<string, unknown>;
    const choices: ViewPreferences = {};
    if (SCALES.includes(value.scale as ViewScale))
      choices.scale = value.scale as ViewScale;
    if (value.touch === "trackpad" || value.touch === "direct")
      choices.touch = value.touch;
    if (value.displays === "all" || value.displays === "one")
      choices.displays = value.displays;
    if (Number.isInteger(value.display) && (value.display as number) >= 0)
      choices.display = value.display as number;
    return choices;
  } catch {
    return {};
  }
}

export function saveViewPreferences(
  machineId: string | undefined,
  change: ViewPreferences,
) {
  if (!machineId) return;
  try {
    localStorage.setItem(
      key(machineId),
      JSON.stringify({ ...readViewPreferences(machineId), ...change }),
    );
  } catch {
    // Storage full or blocked: the choice simply is not remembered.
  }
}

/**
 * Whether to open with every display in one picture: what was chosen last for this computer, and before any choice
 * only on a screen wide enough to read them side by side.
 */
export function startsWithAllDisplays(machineId: string | undefined): boolean {
  const chosen = readViewPreferences(machineId).displays;
  if (chosen) return chosen === "all";
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(min-width: 900px)").matches
  );
}

/** What to change the picture to once it is up, so it opens as it was left; null when it is right already. */
export function openingDisplay(
  machineId: string | undefined,
  now: { count: number; index: number; all: boolean; canShowAll: boolean },
): "all" | number | null {
  if (now.count < 2) return null;
  if (now.canShowAll && startsWithAllDisplays(machineId))
    return now.all ? null : "all";
  const { displays, display } = readViewPreferences(machineId);
  // One that is no longer connected is not asked for.
  if (displays !== "one" || display === undefined || display >= now.count)
    return null;
  return !now.all && now.index === display ? null : display;
}

/** Whether Connect shows all displays of this computer. One that asks each time does so only when that was chosen. */
export function opensWithAllDisplays(machine: {
  id: string;
  accessMode?: string;
  displays?: Parameters<typeof canShowAllDisplays>[0];
}): boolean {
  return (
    canShowAllDisplays(machine.displays ?? []) &&
    (machine.accessMode === "trusted"
      ? startsWithAllDisplays(machine.id)
      : readViewPreferences(machine.id).displays === "all")
  );
}

const STEPS: readonly ViewScale[] = ["fit", "actual", "150", "200"];

/** One zoom step in (`direction` 1) or out (-1) from `current`, staying within Fit … 200 % (review R26). */
export function zoomStep(current: ViewScale, direction: 1 | -1): ViewScale {
  const index = STEPS.indexOf(current);
  return STEPS[Math.min(STEPS.length - 1, Math.max(0, index + direction))]!;
}
