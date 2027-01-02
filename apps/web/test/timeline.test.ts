import assert from "node:assert/strict";
import { test } from "node:test";
import type { Machine } from "@beacon-remote/protocol";
import {
  changeLabel,
  lookLine,
  whyGone,
  type Timeline,
} from "../src/timeline.js";

const pc = (over: Partial<Machine> = {}) =>
  ({ online: false, bootState: null, revokedAt: null, ...over }) as Machine;
const known = (over: Partial<Timeline> = {}): Timeline => ({
  lastHeardAt: "2026-12-29T09:00:00Z",
  signsOff: true,
  others: null,
  changes: [],
  ...over,
});

test("why a computer is gone says what is known and no more", () => {
  assert.match(whyGone(pc(), known({ others: "there" })), /computer itself/);
  assert.match(whyGone(pc(), known({ others: "silent" })), /internet or power/);
  assert.match(whyGone(pc(), known()), /did not shut down normally/);
  assert.match(whyGone(pc(), known({ signsOff: false })), /not known/);
  assert.match(whyGone(pc({ bootState: "asleep" }), known()), /^Asleep since/);
  const off = pc({ bootState: "off" });
  const at = Date.parse(known().lastHeardAt!);
  assert.match(whyGone(off, known(), at + 60_000), /After a restart/);
  assert.match(whyGone(off, known(), at + 600_000), /Turn it on/);
});

test("nothing is added where there is nothing to say", () => {
  for (const machine of [
    pc({ online: true }),
    pc({ revokedAt: "x" }),
    pc({ phone: true }),
    pc({ bootState: "locked" }),
  ])
    assert.equal(whyGone(machine, known()), "");
  assert.equal(whyGone(pc(), null), "");
  assert.equal(whyGone(pc(), known({ lastHeardAt: null })), "");
  assert.equal(changeLabel("something new"), "Unknown");
});

test("what a computer there saw is said as it was seen, and a question nobody took says so", () => {
  const look = { via: "Laptop", at: "2027-01-01T09:00:00Z", late: false };
  assert.match(
    lookLine({ ...look, answer: "answers" }),
    /^Laptop sees it .*may be asleep/,
  );
  assert.match(
    lookLine({ ...look, answer: "silent" }),
    /^Laptop got no answer/,
  );
  assert.match(lookLine({ ...look, answer: "unknown" }), /cannot tell/);
  assert.equal(lookLine({ ...look, answer: null }), "Asking Laptop to look…");
  assert.equal(
    lookLine({ ...look, answer: null, late: true }),
    "Laptop did not answer in time.",
  );
});
