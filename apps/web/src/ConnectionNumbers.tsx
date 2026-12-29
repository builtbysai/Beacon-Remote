import { type ReactNode, useEffect, useState } from "react";
import {
  browserFamily,
  type ConnectionDetails,
  connectionReport,
  connectionRows,
} from "./connection-details.js";
import { connectionAdvice } from "./connection-route.js";
import { type PeerNumbers, peerNumbers } from "./peer-numbers.js";
import type { LineTrouble } from "./trouble.js";
import type { VideoCounters } from "./video-performance.js";

/** The connection's numbers, and a copy of them that has no address, name or id in it. */
export function ConnectionNumbers({ details }: { details: ConnectionDetails }) {
  const [copied, setCopied] = useState("");
  return (
    <div className="connection-numbers">
      <dl>
        {connectionRows(details, Date.now()).map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      <div className="actions">
        <button
          type="button"
          className="secondary"
          onClick={() =>
            void navigator.clipboard
              ?.writeText(
                connectionReport(
                  details,
                  Date.now(),
                  browserFamily(navigator.userAgent),
                ),
              )
              .then(() => setCopied("Copied"))
              .catch(() => setCopied("This browser could not copy."))
          }
        >
          Copy details
        </button>
        {copied && <span role="status">{copied}</span>}
      </div>
      <p className="field-help">The copy has no addresses, names or ids.</p>
    </div>
  );
}

/** The same for a view that measures only while somebody looks. */
export function LiveConnectionNumbers({
  peer,
  video,
  trouble,
  firstFrameMs,
  reconnects,
  lastReconnectAt,
  children,
}: {
  peer: () => RTCPeerConnection | null;
  video: () => HTMLVideoElement | null;
  trouble: LineTrouble | null;
  firstFrameMs: number | null;
  reconnects: number;
  lastReconnectAt: number | null;
  /** What to do about it, right under what is said. */
  children?: ReactNode;
}) {
  const [now, setNow] = useState<
    (PeerNumbers & { fps: number | null; height: number | null }) | null
  >(null);
  const sources = { peer, video };
  const [from] = useState({ current: sources });
  from.current = sources;
  useEffect(() => {
    let over = false;
    let before: VideoCounters | undefined;
    let shown: { frames: number; at: number } | null = null;
    const look = async () => {
      const connection = from.current.peer();
      if (!connection) return;
      const found = peerNumbers(
        await connection.getStats(),
        connection.getConfiguration().iceTransportPolicy,
        before,
      );
      if (over) return;
      before = found.counters;
      const picture = from.current.video();
      const frames = picture?.getVideoPlaybackQuality().totalVideoFrames;
      const at = performance.now();
      const fps =
        shown && frames !== undefined && frames >= shown.frames
          ? ((frames - shown.frames) * 1000) / (at - shown.at)
          : null;
      shown = frames === undefined ? null : { frames, at };
      setNow({ ...found, fps, height: picture?.videoHeight || null });
    };
    const again = () => void look().catch(() => undefined);
    again();
    const timer = setInterval(again, 1000);
    return () => {
      over = true;
      clearInterval(timer);
    };
  }, [from]);
  if (!now) return <p className="connection-advice">Measuring…</p>;
  const ice = from.current.peer()?.iceConnectionState ?? "disconnected";
  const advice =
    (ice === "connected" || ice === "completed" ? trouble?.text : undefined) ??
    connectionAdvice(now.route, ice, now.roundTripMs, now.video.lossPct);
  return (
    <>
      <p className="connection-advice">{advice}</p>
      {children}
      <ConnectionNumbers
        details={{
          advice,
          route: now.route,
          candidateTypes: now.candidateTypes,
          iceState: ice,
          policy: now.policy,
          roundTripMs: now.roundTripMs,
          ...now.video,
          presentedFps: now.fps,
          pictureHeight: now.height,
          decodedFrames: now.counters?.framesDecoded ?? 0,
          firstFrameMs,
          reconnects,
          lastReconnectAt,
        }}
      />
    </>
  );
}
