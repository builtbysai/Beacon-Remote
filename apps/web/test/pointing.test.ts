import assert from "node:assert/strict";
import { test } from "node:test";
import { PointingClient } from "../src/pointing.js";

test("marks are shares of the shared screen, and the beginning of a line is never left out", () => {
  const sent: unknown[] = [];
  let now = 0;
  const state = { open: true };
  const client = new PointingClient(
    {
      get open() {
        return state.open;
      },
      send: (text) => sent.push(JSON.parse(text)),
    },
    () => now,
  );
  client.point({ x: 1, y: 1 });
  assert.equal(client.receive("{}"), false);
  assert.deepEqual(sent, [], "nothing goes before the size is known");
  assert.equal(
    client.receive(
      JSON.stringify({ type: "display", id: "A", width: 1921, height: 1081 }),
    ),
    true,
  );
  client.point({ x: 1920, y: 540 });
  client.point({ x: 5, y: 5 });
  client.draw({ x: 0, y: 0 }, true);
  now = 20;
  client.draw({ x: 1920, y: 1080 }, false);
  state.open = false;
  now = 40;
  client.point({ x: 0, y: 0 });
  assert.deepEqual(sent, [
    { type: "point", x: 65535, y: 32768 },
    { type: "draw", x: 0, y: 0, start: true },
    { type: "draw", x: 65535, y: 65535, start: false },
  ]);
});
