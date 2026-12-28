import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { Machine } from "@beacon-remote/protocol";
import { DeviceActions } from "../src/DeviceActions.js";

test("the owner sees success only after a verified receipt", () => {
  function render(fields: Partial<Machine>) {
    return renderToStaticMarkup(
      createElement(DeviceActions, {
        machine: fields as Machine,
        onChanged: async () => {},
        onRevoke: async () => {},
        onClear: () => {},
      }),
    );
  }
  const pending = { uninstallPending: true };
  assert.match(render(pending), /come online/);
  assert.match(
    render({ ...pending, removalStage: "incomplete" }),
    /Cleanup is incomplete/,
  );
  assert.match(
    render({ ...pending, removalStage: "finalizing" }),
    /final file deletion/,
  );
  assert.match(
    render({ ...pending, removalStage: "unknown" }),
    /status is unknown/,
  );
  const completed = { uninstalledAt: new Date().toISOString() };
  assert.match(render(completed), /not verified/);
  assert.match(
    render({ ...completed, removalStage: "verified" }),
    /device reported that Beacon Remote was removed/,
  );
});
