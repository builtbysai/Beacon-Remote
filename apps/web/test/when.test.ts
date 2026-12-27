import assert from "node:assert/strict";
import test from "node:test";
import { when } from "../src/when.js";

test("a time says only as much of the date as it needs", () => {
  const now = new Date(2026, 11, 26, 20, 0);
  const said = (...at: [number, number, number, number]) =>
    when(new Date(...at).toISOString(), now);
  assert.doesNotMatch(said(2026, 11, 26, 8), /26/);
  assert.match(said(2026, 11, 25, 8), /25/);
  assert.doesNotMatch(said(2026, 11, 25, 8), /2026/);
  assert.match(said(2025, 11, 26, 8), /2025/);
});
