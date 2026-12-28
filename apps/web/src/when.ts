/** A time as short as it can be and still be clear: today needs no date, this year needs no year. */
export function when(iso: string, now = new Date()): string {
  const at = new Date(iso);
  const time: Intl.DateTimeFormatOptions = {
    hour: "numeric",
    minute: "2-digit",
  };
  if (at.toDateString() === now.toDateString())
    return at.toLocaleTimeString([], time);
  return at.toLocaleString([], {
    month: "short",
    day: "numeric",
    ...(at.getFullYear() === now.getFullYear() ? time : { year: "numeric" }),
  });
}

/** Newest first. What reads the same twice within a few seconds (both ends report it) is shown once. */
export function withoutRepeats<
  T extends { action: string; occurredAt: string },
>(events: T[], words: (event: T) => string = ({ action }) => action): T[] {
  return events.filter((event, at) => {
    const newer = events[at - 1];
    return (
      !newer ||
      words(newer) !== words(event) ||
      Math.abs(Date.parse(newer.occurredAt) - Date.parse(event.occurredAt)) >
        5000
    );
  });
}
