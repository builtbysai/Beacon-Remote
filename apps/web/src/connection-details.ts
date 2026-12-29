/**
 * The Connection panel's numbers as plain text that can be pasted into a note or an issue (roadmap P0 6). It is built
 * only from the measured values named here, so no address, name, account, device or session id can end up in it.
 */
export type ConnectionDetails = {
  advice: string;
  route: string;
  candidateTypes: string;
  iceState: string;
  policy: string;
  roundTripMs: number | null;
  controlRoundTripMs: number | null;
  lossPct: number | null;
  bitrateMbps: number | null;
  presentedFps: number | null;
  decodedFrames: number;
  droppedFrames: number | null;
  decodeMs: number | null;
  jitterBufferMs: number | null;
  pictureHeight: number | null;
  firstFrameMs: number | null;
  reconnects: number;
  lastReconnectAt: number | null;
};

const NOT_MEASURED = "Not measured";

function round(value: number | null, digits: number, unit: string): string {
  if (value === null || !Number.isFinite(value)) return NOT_MEASURED;
  return `${value.toFixed(digits)}${unit}`;
}

/** "Never", "Just now", "40 s ago", "3 min ago", "2 h ago": relative, so the copy carries no clock time. */
export function sinceReconnect(at: number | null, now: number): string {
  if (at === null) return "Never";
  const seconds = Math.max(0, Math.round((now - at) / 1000));
  if (seconds < 5) return "Just now";
  if (seconds < 60) return `${seconds} s ago`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  return `${Math.floor(minutes / 60)} h ago`;
}

/** The rows shown in the panel and copied, in one order. */
export function connectionRows(
  details: ConnectionDetails,
  now: number,
): [label: string, value: string][] {
  return [
    ["Route", details.route],
    ["Candidate types", details.candidateTypes],
    ["ICE state", details.iceState],
    ["Browser ICE policy", details.policy],
    ["Round trip", round(details.roundTripMs, 0, " ms")],
    ["Control round trip", round(details.controlRoundTripMs, 0, " ms")],
    ["Packet loss", round(details.lossPct, 1, " %")],
    ["Video bitrate", round(details.bitrateMbps, 2, " Mbps")],
    ["Presented FPS", round(details.presentedFps, 1, "")],
    ["Picture height", round(details.pictureHeight, 0, " px")],
    ["Decoded frames", String(details.decodedFrames)],
    [
      "Dropped frames in sample",
      details.droppedFrames === null
        ? NOT_MEASURED
        : String(details.droppedFrames),
    ],
    ["Decode", round(details.decodeMs, 1, " ms")],
    ["Video buffer", round(details.jitterBufferMs, 1, " ms")],
    ["First picture", round(details.firstFrameMs, 0, " ms")],
    [
      "Last reconnect",
      details.reconnects === 0
        ? "Never"
        : `${sinceReconnect(details.lastReconnectAt, now)} (${details.reconnects} in this session)`,
    ],
  ];
}

export function connectionReport(
  details: ConnectionDetails,
  now: number,
  browser: string,
): string {
  return [
    `Beacon Remote connection · ${details.advice}`,
    ...connectionRows(details, now).map(
      ([label, value]) => `${label}: ${value}`,
    ),
    `Browser: ${browser}`,
  ].join("\n");
}

/**
 * The browser's family and major version only, never the full user agent string, which can carry a device model
 * and build numbers.
 */
export function browserFamily(userAgent: string): string {
  const found = [
    /(Edg)\/(\d+)/,
    /(OPR)\/(\d+)/,
    /(Firefox)\/(\d+)/,
    /(Chrome)\/(\d+)/,
    /Version\/(\d+)[^ ]* (?:Mobile\/\S+ )?(Safari)/,
  ];
  const names: Record<string, string> = {
    Edg: "Edge",
    OPR: "Opera",
    Firefox: "Firefox",
    Chrome: "Chrome",
    Safari: "Safari",
  };
  for (const pattern of found) {
    const match = pattern.exec(userAgent);
    if (!match) continue;
    const [name, version] =
      match[2] && /^\d+$/.test(match[2])
        ? [match[1], match[2]]
        : [match[2], match[1]];
    const os = /Android/.test(userAgent)
      ? "Android"
      : /iPhone|iPad/.test(userAgent)
        ? "iOS"
        : /Windows/.test(userAgent)
          ? "Windows"
          : /Mac OS X/.test(userAgent)
            ? "macOS"
            : /Linux/.test(userAgent)
              ? "Linux"
              : "";
    return `${names[name ?? ""] ?? name} ${version}${os ? ` on ${os}` : ""}`;
  }
  return "Unknown";
}
