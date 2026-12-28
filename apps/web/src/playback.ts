// A browser can settle play() after Stop, unmount, or a replaced grant.
// Commit the result only while the request's original session is still live.
export async function playForSession(
  play: () => Promise<void>,
  isLive: () => boolean,
  onPlaying: () => void,
  onBlocked: () => void,
): Promise<void> {
  if (!isLive()) return;
  try {
    await play();
  } catch (error) {
    // Only when the browser wants a tap first. A picture whose sound joined while it started was merely interrupted,
    // and plays by itself.
    if (isLive() && (error as Error).name === "NotAllowedError") onBlocked();
    return;
  }
  if (isLive()) onPlaying();
}
