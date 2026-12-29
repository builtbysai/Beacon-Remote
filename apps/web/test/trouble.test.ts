import assert from "node:assert/strict";
import { test } from "node:test";
import type { Machine } from "@beacon-remote/protocol";
import {
  LINE_SAMPLES,
  lineTrouble,
  type LineSample,
  whyAway,
  whyLost,
} from "../src/trouble.js";

const NOW = Date.parse("2026-12-29T12:00:00Z");
const pc = (over: Partial<Machine>) =>
  ({
    online: false,
    bootState: null,
    revokedAt: null,
    lastSeenAt: "2026-12-29T09:00:00Z",
    ...over,
  }) as Machine;

test("a device that is away says what to do about it", () => {
  assert.equal(whyAway(pc({ online: true }), NOW), "");
  assert.match(
    whyAway(pc({ bootState: "asleep", canWake: true }), NOW),
    /Wake/,
  );
  // Nothing there can wake it: a button that does not exist is not suggested.
  assert.match(whyAway(pc({ bootState: "asleep" }), NOW), /Press a key/);
  assert.match(whyAway(pc({ bootState: "off" }), NOW), /Turn it on/);
  assert.match(whyAway(pc({ bootState: "starting" }), NOW), /Go online/);
  assert.equal(
    whyAway(
      pc({ bootState: "starting", lastSeenAt: "2026-12-29T11:59:00Z" }),
      NOW,
    ),
    "Reconnecting…",
  );
  assert.match(whyAway(pc({}), NOW), /power and network/);
  assert.match(whyAway(pc({ phone: true }), NOW), /on the phone/);
  assert.match(whyAway(pc({ online: true, revokedAt: "x" }), NOW), /Removed/);
});

test("a lost connection is explained, this side first", () => {
  assert.match(whyLost(pc({ bootState: "off" }), false, false), /no internet/);
  assert.match(whyLost(pc({ bootState: "off" }), true, false), /Turn it on/);
  assert.match(whyLost(pc({ online: true }), true, false), /firewall or VPN/);
  assert.match(
    whyLost(pc({ online: true, homeOnly: true }), true, false),
    /own network/,
  );
  assert.match(whyLost(pc({ online: true }), true, true), /does not hold/);
  // The sign-in screen can be connected to, so being locked is not the reason.
  assert.equal(whyLost(pc({ bootState: "locked" }), true, false), "");
  assert.equal(whyLost(undefined, true, false), "");
});

const fine: LineSample = {
  route: "Direct",
  roundTripMs: 20,
  lossPct: 0,
  decodeMs: 4,
  bitrateMbps: 3,
};
const steady = (over: Partial<LineSample>) =>
  Array.from({ length: LINE_SAMPLES }, () => ({ ...fine, ...over }));
const never = { count: 0, lastAt: null };

test("a running connection names its trouble, and only a lasting one", () => {
  assert.equal(lineTrouble(steady({}), never), null);
  assert.match(lineTrouble(steady({ lossPct: 7.6 }), never)!.text, /8%/);
  assert.match(
    lineTrouble(steady({ roundTripMs: 500, route: "Relayed" }), never)!.text,
    /relay/,
  );
  assert.match(
    lineTrouble(steady({ roundTripMs: 500 }), never)!.text,
    /Slow line/,
  );
  const slowHere = lineTrouble(steady({ decodeMs: 60 }), never)!;
  assert.match(slowHere.text, /This device is slow/);
  assert.equal(slowHere.lessDataHelps, false);
  // Less data is offered only where the picture takes more than it would then.
  assert.equal(
    lineTrouble(steady({ roundTripMs: 500 }), never)!.lessDataHelps,
    true,
  );
  assert.equal(
    lineTrouble(steady({ roundTripMs: 500, bitrateMbps: 0.3 }), never)!
      .lessDataHelps,
    false,
  );
  // One bad second, too few samples, or nothing measured: no claim.
  assert.equal(
    lineTrouble([...steady({}).slice(1), { ...fine, lossPct: 40 }], never),
    null,
  );
  assert.equal(lineTrouble(steady({ lossPct: 40 }).slice(1), never), null);
  assert.equal(
    lineTrouble(
      steady({ lossPct: null, roundTripMs: null, decodeMs: null }),
      never,
    ),
    null,
  );
});

test("a connection that keeps dropping says so until it has held for a while", () => {
  assert.match(
    lineTrouble([], { count: 3, lastAt: NOW - 60_000 }, NOW)!.text,
    /3 times/,
  );
  assert.equal(lineTrouble([], { count: 2, lastAt: NOW - 60_000 }, NOW), null);
  assert.equal(
    lineTrouble(steady({}), { count: 5, lastAt: NOW - 11 * 60_000 }, NOW),
    null,
  );
});
