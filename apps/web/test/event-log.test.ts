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
  for (const message of [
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
      /secret|salary|KeyP|Sam|words/,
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
