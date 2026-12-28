import assert from "node:assert/strict";
import { test } from "node:test";
import { describeMessage } from "../src/event-log.js";

test("a message leaves its type and how it went, never its content", () => {
  assert.deepEqual(
    describeMessage(
      JSON.stringify({
        type: "display",
        monitor: 2,
        monitors: 3,
        reason: "moved",
        title: "Bank letter",
      }),
    ),
    { type: "display", detail: "monitor=2 monitors=3 reason=moved" },
  );
  // Input travels in an envelope: named by what it is, never by which key.
  assert.deepEqual(
    describeMessage(
      JSON.stringify({
        version: 1,
        sequence: 4,
        input: { type: "select_monitor", index: 1 },
      }),
    ),
    { type: "select_monitor", detail: "index=1" },
  );
  for (const message of [
    { version: 1, input: { type: "key", code: "keyp", text: "secret" } },
    { type: "check", code: 482913 },
    { type: "text", text: "my secret" },
    { type: "key", key: "p", code: "KeyP" },
    { t: "offer", name: "salary.xlsx", size: 5 },
    {
      type: "clipboard",
      data: "secret",
      reason: "Could not read C:\\Users\\Sam",
    },
    { type: "Not a type secret", status: "Two words" },
  ])
    assert.doesNotMatch(
      JSON.stringify(describeMessage(JSON.stringify(message))),
      /secret|salary|keyp|KeyP|Sam|words|482913/,
    );
  assert.deepEqual(describeMessage("dir C:\\private"), {
    type: "text",
    detail: "",
  });
  assert.deepEqual(describeMessage(new ArrayBuffer(4)), {
    type: "data",
    detail: "",
  });
});
