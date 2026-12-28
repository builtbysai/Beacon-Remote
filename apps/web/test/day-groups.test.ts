import assert from "node:assert/strict";
import { test } from "node:test";
import { byDay, lasted } from "../src/day-groups.js";
import { withoutRepeats } from "../src/when.js";
import { isConnection } from "../src/AccountPanels.js";

const at = (day: number, hour: number) =>
  new Date(2026, 11, day, hour).toISOString();

test("history is grouped by the reader's own day, newest first", () => {
  const groups = byDay(
    [at(28, 9), at(28, 0), at(27, 23), at(20, 8)],
    (iso) => iso,
    new Date(2026, 11, 28, 10),
  );
  assert.deepEqual(
    groups.map(({ day, items }) => [day, items.length]).slice(0, 2),
    [
      ["Today", 2],
      ["Yesterday", 1],
    ],
  );
  assert.equal(groups.length, 3);
});

test("a length is only given when the end is known", () => {
  assert.equal(lasted(at(28, 9), null), null);
  assert.equal(lasted(at(28, 9), at(28, 8)), null);
  assert.equal(lasted(at(28, 9), at(28, 9)), "Under a minute");
  assert.equal(lasted(at(28, 9), at(28, 11)), "2 h");
});

test("two reports of one event are shown once, whatever each was called", () => {
  const events = [
    { action: "a.closed", machineName: "PC", occurredAt: at(28, 9) },
    { action: "b.closed", machineName: "PC", occurredAt: at(28, 9) },
  ];
  assert.equal(withoutRepeats(events).length, 2);
  assert.equal(withoutRepeats(events, () => "Connection closed").length, 1);
});

test("the Sessions filter covers connections to one's own computers", () => {
  assert.ok(isConnection("desktop.session.started"));
  assert.ok(isConnection("signin.lease.created"));
  assert.ok(!isConnection("machine.renamed"));
});
