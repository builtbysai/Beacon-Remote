// The input channel closing is usually the first sign that the device lost its connection: it closes the picture to
// start it again. A session that can be resumed is resumed then. Broken messages on the channel still end it, and so
// does a channel that keeps closing.
const MAX_LOSSES = 3;
const LOSS_SPAN_MS = 60_000;

export function inputLossRecovers(
  cause: string | undefined,
  resumable: boolean,
  losses: number[],
  now: number,
) {
  if (!resumable || (cause !== "input-closed" && cause !== "input-error"))
    return false;
  const lately = losses.filter((at) => now - at < LOSS_SPAN_MS);
  losses.splice(0, losses.length, ...lately, now);
  return lately.length < MAX_LOSSES;
}
