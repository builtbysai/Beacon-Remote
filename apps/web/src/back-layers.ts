/**
 * The phone's Back closes one thing at a time: the window on top, then what lies under it. Each thing that covers the page
 * adds one step to the history, numbered by how deep it lies, so a Back that undoes the top step closes only the top one.
 */
type Steps = Pick<History, "state" | "pushState" | "back">;

export function layerOf(state: unknown): number {
  const layer = (state as { layer?: unknown } | null)?.layer;
  return typeof layer === "number" && Number.isInteger(layer) && layer > 0
    ? layer
    : 0;
}

/** Adds this thing's step over whatever is open now, and says how deep it lies. */
export function addLayer(history: Steps, kind: string): number {
  const layer = layerOf(history.state) + 1;
  history.pushState({ [kind]: true, layer }, "");
  return layer;
}

/** After a Back: this thing's own step was undone, so it closes. A step over it that was undone leaves it open. */
export function layerLeft(history: Steps, layer: number): boolean {
  return layerOf(history.state) < layer;
}

/** Closed another way: its step goes too, but only while it is still the top one (not after a link to another page). */
export function dropLayer(history: Steps, layer: number) {
  if (layerOf(history.state) === layer) history.back();
}
