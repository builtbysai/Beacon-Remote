import type { FastifyRequest } from "fastify";

/** "Chrome on Windows", from what the browser says about itself; null when it is not a browser this can name. */
export function browserName(agent: string | undefined): string | null {
  if (!agent) return null;
  const browser = /Edg(e|A|iOS)?\//.test(agent)
    ? "Edge"
    : /OPR\//.test(agent)
      ? "Opera"
      : /SamsungBrowser\//.test(agent)
        ? "Samsung Internet"
        : /(Firefox|FxiOS)\//.test(agent)
          ? "Firefox"
          : /(Chrome|CriOS)\//.test(agent)
            ? "Chrome"
            : /Safari\//.test(agent)
              ? "Safari"
              : null;
  const system = /iPhone/.test(agent)
    ? "iPhone"
    : /iPad/.test(agent)
      ? "iPad"
      : /Android/.test(agent)
        ? "Android"
        : /Windows/.test(agent)
          ? "Windows"
          : /Mac OS/.test(agent)
            ? "Mac"
            : /CrOS/.test(agent)
              ? "Chromebook"
              : /Linux/.test(agent)
                ? "Linux"
                : null;
  return browser && system ? `${browser} on ${system}` : null;
}

export type AskedFrom = { browser: string | null; timeZone: string | null };

/** Which browser asked and its time zone. Both are what the browser says, so they are only ever shown, never trusted. */
export function askedFrom(request: FastifyRequest): AskedFrom {
  const zone = request.headers["x-time-zone"];
  let timeZone: string | null = null;
  if (typeof zone === "string" && /^[A-Za-z0-9_+/-]{1,64}$/.test(zone))
    try {
      new Intl.DateTimeFormat("en-US", { timeZone: zone });
      timeZone = zone;
    } catch {
      // Not a zone this server knows.
    }
  return { browser: browserName(request.headers["user-agent"]), timeZone };
}

const parts = (timeZone: string | null): Intl.DateTimeFormatOptions => ({
  timeZone: timeZone ?? "UTC",
  hour: "numeric",
  minute: "2-digit",
  timeZoneName: "short",
});
/** "December 26, 7:40 PM EST". The zone is always written out. */
export const dayAndTime = (at: Date, timeZone: string | null) =>
  new Intl.DateTimeFormat("en-US", {
    ...parts(timeZone),
    month: "long",
    day: "numeric",
  })
    .format(at)
    .replace(" at ", ", ");
