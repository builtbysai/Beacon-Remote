import assert from "node:assert/strict";
import { test } from "node:test";
import { peerNumbers } from "../src/peer-numbers.js";

const sample = (at: number, frames: number, local = "host") => [
  { id: "T", type: "transport", selectedCandidatePairId: "P" },
  {
    id: "P",
    type: "candidate-pair",
    localCandidateId: "L",
    remoteCandidateId: "R",
    currentRoundTripTime: 0.012,
  },
  // Not the pair in use.
  { id: "Q", type: "candidate-pair", currentRoundTripTime: 9 },
  {
    id: "L",
    type: "local-candidate",
    candidateType: local,
    address: "10.1.2.3",
  },
  {
    id: "R",
    type: "remote-candidate",
    candidateType: "srflx",
    address: "10.3.2.1",
  },
  {
    id: "V",
    type: "inbound-rtp",
    kind: "video",
    timestamp: at,
    bytesReceived: frames * 1000,
    framesDecoded: frames,
  },
];

test("the pair in use gives the route and delay, two samples the bit rate, and no address comes along", () => {
  const first = peerNumbers(sample(1000, 10), "all");
  assert.equal(first.route, "Direct");
  assert.equal(first.roundTripMs, 12);
  assert.equal(first.video.bitrateMbps, null);
  const second = peerNumbers(sample(2000, 135), "all", first.counters);
  assert.equal(second.video.bitrateMbps, 1);
  const { counters: _, ...shown } = second;
  assert.ok(!JSON.stringify(shown).includes("10."));
  assert.equal(peerNumbers(sample(1, 1, "relay"), "all").route, "Relayed");
});
test("a connection without a chosen pair or a picture yet has no numbers", () => {
  const found = peerNumbers([], undefined);
  assert.equal(found.route, "Unavailable");
  assert.equal(found.roundTripMs, null);
  assert.equal(found.video.bitrateMbps, null);
});
