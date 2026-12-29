import assert from "node:assert/strict";
import { test } from "node:test";
import {
  browserFamily,
  connectionReport,
  connectionRows,
  sinceReconnect,
  type ConnectionDetails,
} from "../src/connection-details.js";

const details: ConnectionDetails = {
  advice: "Good · direct",
  route: "Direct",
  candidateTypes: "host / srflx",
  iceState: "connected",
  policy: "all",
  roundTripMs: 14.4,
  controlRoundTripMs: 21.6,
  lossPct: 0.25,
  bitrateMbps: 6.5,
  presentedFps: 59.94,
  decodedFrames: 1200,
  droppedFrames: 0,
  decodeMs: 2.25,
  jitterBufferMs: 12.5,
  pictureHeight: 1080,
  firstFrameMs: 640,
  receiveToDecodeMs: 5,
  approvalMs: 300,
  relays: [1, 1],
  iceError: null,
  reconnects: 0,
  lastReconnectAt: null,
};

test("every row the roadmap names is in the panel", () => {
  const labels = connectionRows(details, 0).map(([label]) => label);
  for (const needed of [
    "Route",
    "Round trip",
    "Bit rate",
    "Packet loss",
    "Frames per second",
    "Decode",
    "Last reconnect",
  ])
    assert.ok(labels.includes(needed), needed);
});

test("the copy is plain text with the advice first and rounded numbers", () => {
  const text = connectionReport(details, 0, "Chrome 131 on Windows");
  const lines = text.split("\n");
  assert.equal(lines[0], "Beacon Remote connection · Good · direct");
  assert.ok(lines.includes("Round trip: 14 ms"));
  assert.ok(lines.includes("Packet loss: 0.3 %"));
  assert.ok(lines.includes("Bit rate: 6.50 Mbps"));
  assert.ok(lines.includes("Last reconnect: Never"));
  assert.equal(lines.at(-1), "Browser: Chrome 131 on Windows");
});

test("values not measured say so instead of showing zero", () => {
  const text = connectionReport(
    {
      ...details,
      roundTripMs: null,
      lossPct: null,
      bitrateMbps: NaN,
      droppedFrames: null,
    },
    0,
    "Unknown",
  );
  assert.ok(text.includes("Round trip: Not measured"));
  assert.ok(text.includes("Packet loss: Not measured"));
  assert.ok(text.includes("Bit rate: Not measured"));
  assert.ok(text.includes("Frames dropped just now: Not measured"));
});

test("the last reconnect is relative and counted", () => {
  const rows = connectionRows(
    { ...details, reconnects: 2, lastReconnectAt: 1_000 },
    1_000 + 95_000,
  );
  assert.deepEqual(
    rows.find(([label]) => label === "Last reconnect"),
    ["Last reconnect", "1 min ago (2 in this session)"],
  );
  assert.equal(sinceReconnect(null, 0), "Never");
  assert.equal(sinceReconnect(1000, 2000), "Just now");
  assert.equal(sinceReconnect(0, 40_000), "40 s ago");
  assert.equal(sinceReconnect(0, 7_300_000), "2 h ago");
  assert.equal(sinceReconnect(5000, 0), "Just now");
});

test("only the browser's family and major version are copied", () => {
  const cases: [string, string][] = [
    [
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.86 Safari/537.36",
      "Chrome 131 on Windows",
    ],
    [
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.2903.70",
      "Edge 131 on Windows",
    ],
    [
      "Mozilla/5.0 (Linux; Android 14; Pixel 8 Build/AP2A.240905.003) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.81 Mobile Safari/537.36",
      "Chrome 131 on Android",
    ],
    [
      "Mozilla/5.0 (iPhone; CPU iPhone OS 17_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.2 Mobile/15E148 Safari/604.1",
      "Safari 17 on iOS",
    ],
    [
      "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
      "Firefox 133 on Linux",
    ],
    ["curl/8.5", "Unknown"],
  ];
  for (const [agent, expected] of cases)
    assert.equal(browserFamily(agent), expected);
  assert.ok(!browserFamily(cases[2]![0]).includes("Pixel"));
});
