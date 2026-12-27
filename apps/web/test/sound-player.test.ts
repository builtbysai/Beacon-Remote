import assert from "node:assert/strict";
import { test } from "node:test";
import { LEAD_SECONDS, SoundSchedule } from "../src/sound-player.js";

const FRAME = 0.02;
const close = (a: number | null, b: number) =>
  assert.ok(a !== null && Math.abs(a - b) < 1e-9, `${a} is not ${b}`);

test("sound plays back to back, a little ahead of now", () => {
  const schedule = new SoundSchedule();
  close(schedule.next(10, FRAME), 10 + LEAD_SECONDS);
  close(schedule.next(10.02, FRAME), 10 + LEAD_SECONDS + FRAME);
  // After a pause it starts a little ahead of now again.
  close(schedule.next(20, FRAME), 20 + LEAD_SECONDS);
});

test("an uneven connection gets a longer lead, and never two frames at once", () => {
  const schedule = new SoundSchedule();
  let until = 0;
  // Every 200 ms nothing, then ten frames together.
  const gaps: number[] = [];
  for (let burst = 0; burst < 20; burst++)
    for (let frame = 0; frame < 10; frame++) {
      const start = schedule.next(10 + burst * 0.2, FRAME);
      if (start === null) continue;
      assert.ok(start >= until - 1e-9, "two frames would play at once");
      if (start > until + 1e-9 && until > 0) gaps.push(burst);
      until = start + FRAME;
    }
  // It settles instead of breaking up for as long as it lasts.
  assert.ok(
    gaps.every((burst) => burst < 5),
    `gaps in bursts ${gaps}`,
  );
});

test("sound that piles up is left out until the queue is short again", () => {
  const schedule = new SoundSchedule();
  const starts = Array.from({ length: 40 }, () => schedule.next(10, FRAME));
  assert.ok(starts.some((start) => start === null));
  assert.ok(starts.every((start) => start === null || start < 10.3));
  // Time passes, the queue is short: it carries on straight after what still plays.
  const last = Math.max(...starts.map((start) => start ?? 0));
  close(schedule.next(last - 0.02, FRAME), last + FRAME);
});
