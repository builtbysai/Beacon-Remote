import {
  classifyConnectionRoute,
  type ConnectionRoute,
} from "./connection-route.js";
import {
  type VideoCounters,
  type VideoPerformance,
  videoPerformance,
} from "./video-performance.js";

export type PeerNumbers = {
  route: ConnectionRoute;
  /** How each side is reached, never its address. */
  candidateTypes: string;
  policy: string;
  roundTripMs: number | null;
  video: VideoPerformance;
  counters: VideoCounters | undefined;
};

type Report = {
  id: string;
  type: string;
  kind?: string;
  selectedCandidatePairId?: string;
  localCandidateId?: string;
  remoteCandidateId?: string;
  candidateType?: string;
  currentRoundTripTime?: number;
};

/** What the browser's own counters say about a connection, against the sample before. */
export function peerNumbers(
  stats: { forEach: (each: (report: Report) => void) => void },
  policy: RTCIceTransportPolicy | undefined,
  before?: VideoCounters,
): PeerNumbers {
  const reports = new Map<string, Report>();
  let counters: VideoCounters | undefined;
  let selected = "";
  stats.forEach((report) => {
    reports.set(report.id, report);
    if (report.type === "inbound-rtp" && report.kind === "video")
      counters = report as unknown as VideoCounters;
    if (report.type === "transport")
      selected = report.selectedCandidatePairId ?? selected;
  });
  const pair = reports.get(selected);
  const kind = (id?: string) => reports.get(id ?? "")?.candidateType ?? "";
  const local = kind(pair?.localCandidateId);
  const remote = kind(pair?.remoteCandidateId);
  const rtt = pair?.currentRoundTripTime;
  return {
    route: pair
      ? classifyConnectionRoute(local, remote, policy)
      : "Unavailable",
    candidateTypes: `${local || "unknown"} / ${remote || "unknown"}`,
    policy: policy ?? "all",
    roundTripMs:
      typeof rtt === "number" && Number.isFinite(rtt) && rtt >= 0
        ? rtt * 1000
        : null,
    video: videoPerformance(counters ?? { id: "", timestamp: 0 }, before),
    counters,
  };
}
