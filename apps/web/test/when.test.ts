import assert from "node:assert/strict";
import test from "node:test";
import { when, withoutRepeats } from "../src/when.js";

test("a time says only as much of the date as it needs", () => {
  const now = new Date(2026, 11, 26, 20, 0);
  const said = (...at: [number, number, number, number]) =>
    when(new Date(...at).toISOString(), now);
  assert.doesNotMatch(said(2026, 11, 26, 8), /26/);
  assert.match(said(2026, 11, 25, 8), /25/);
  assert.doesNotMatch(said(2026, 11, 25, 8), /2026/);
  assert.match(said(2025, 11, 26, 8), /2025/);
});

test("the same event reported by both ends is shown once", () => {
  const event = (action: string, second: number) => ({
    action,
    occurredAt: new Date(Date.UTC(2026, 0, 1, 0, 0, second)).toISOString(),
  });
  const shown = withoutRepeats([
    event("closed", 30),
    event("closed", 30),
    event("opened", 20),
    event("closed", 10),
  ]);
  assert.deepEqual(
    shown.map((one) => one.action),
    ["closed", "opened", "closed"],
  );
});
