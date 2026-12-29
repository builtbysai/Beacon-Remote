// The input channel closing is usually the first sign that the device lost its connection: it closes the picture to
// start it again. A session that can be resumed is resumed then. Broken messages on the channel still end it, and so
// does a channel that closes again and again right after it opened. A bad network is not that: once the channel has worked
// for a while, the count starts anew, because an approval lasts until the session ends.
const MAX_LOSSES = 6;
const WORKED_MS = 5_000;
const LOSS_SPAN_MS = 60_000;

export function inputLossRecovers(
  cause: string | undefined,
  resumable: boolean,
  losses: number[],
  now: number,
  /** How long the channel worked before it closed. */
  worked: number,
) {
  if (!resumable || (cause !== "input-closed" && cause !== "input-error"))
    return false;
  if (worked >= WORKED_MS) losses.length = 0;
  const lately = losses.filter((at) => now - at < LOSS_SPAN_MS);
  losses.splice(0, losses.length, ...lately, now);
  return lately.length < MAX_LOSSES;
}
