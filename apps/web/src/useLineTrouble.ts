import { type RefObject, useEffect, useRef, useState } from "react";
import { peerNumbers } from "./peer-numbers.js";
import {
  LINE_SAMPLES,
  type LineSample,
  lineTrouble,
  type LineTrouble,
} from "./trouble.js";
import type { VideoCounters } from "./video-performance.js";

const EVERY_MS = 3000;

/** Watches a running connection and says what is wrong with it, if anything. */
export function useLineTrouble(
  peer: () => RTCPeerConnection | null,
  came: RefObject<{ again: number; at: number | null }>,
  running: boolean,
): LineTrouble | null {
  const [trouble, setTrouble] = useState<LineTrouble | null>(null);
  const from = useRef(peer);
  from.current = peer;
  useEffect(() => {
    if (!running) {
      setTrouble(null);
      return;
    }
    let over = false;
    let before: VideoCounters | undefined;
    let samples: LineSample[] = [];
    const look = async () => {
      const connection = from.current();
      if (!connection) return;
      const found = peerNumbers(
        await connection.getStats(),
        connection.getConfiguration().iceTransportPolicy,
        before,
      );
      if (over) return;
      before = found.counters;
      samples = [...samples, { ...found, ...found.video }].slice(-LINE_SAMPLES);
      const { again: count, at: lastAt } = came.current;
      const next = lineTrouble(samples, { count, lastAt });
      setTrouble((now) =>
        now?.text === next?.text && now?.lessDataHelps === next?.lessDataHelps
          ? now
          : next,
      );
    };
    const timer = setInterval(
      () => void look().catch(() => undefined),
      EVERY_MS,
    );
    return () => {
      over = true;
      clearInterval(timer);
    };
  }, [came, running]);
  return trouble;
}
