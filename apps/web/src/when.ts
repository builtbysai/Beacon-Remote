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
