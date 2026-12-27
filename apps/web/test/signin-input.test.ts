import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import {
  signInCursor,
  signInEnded,
  signInIdle,
  signInDisplay,
  signInInput,
  signInAttentionReply,
} from "../src/signin-input.js";
test("sign-in input uses the native namespace and positive sequence without ordinary grants or forbidden capabilities", () => {
  let live = true;
  const scope = {
    leaseId: randomUUID(),
    instanceId: randomUUID(),
    consoleSessionId: 1,
    live: () => live,
  };
  const body = JSON.parse(signInInput(scope, 1, { type: "keep_alive" }));
  assert.equal(body.scope, "windows:sign-in");
  assert.equal(body.leaseId, scope.leaseId);
  assert.equal(body.instanceId, scope.instanceId);
  assert.equal(body.consoleSessionId, 1);
  assert.equal(body.sequence, 1);
  assert.equal("sessionId" in body, false);
  assert.deepEqual(
    JSON.parse(signInInput(scope, 2, { type: "secure_attention" })).input,
    { type: "secure_attention" },
  );
  assert.throws(() =>
    signInInput(scope, 2, { type: "secure_attention", command: "anything" }),
  );
  assert.throws(() =>
    signInInput(scope, Number.MAX_SAFE_INTEGER + 1, {
      type: "secure_attention",
    }),
  );
  // Privacy mode on the owner's desktop: exactly one boolean.
  assert.deepEqual(
    JSON.parse(signInInput(scope, 3, { type: "local_privacy", blank: true }))
      .input,
    { type: "local_privacy", blank: true },
  );
  assert.throws(() =>
    signInInput(scope, 3, { type: "local_privacy", blank: "yes" }),
  );
  assert.throws(() =>
    signInInput(scope, 3, { type: "local_privacy", blank: true, all: true }),
  );
  // Showing another monitor: an index from 0 to 15, nothing else.
  assert.deepEqual(
    JSON.parse(signInInput(scope, 4, { type: "select_monitor", index: 1 }))
      .input,
    { type: "select_monitor", index: 1 },
  );
  assert.throws(() =>
    signInInput(scope, 4, { type: "select_monitor", index: 16 }),
  );
  assert.throws(() =>
    signInInput(scope, 4, { type: "select_monitor", index: -1 }),
  );
  assert.throws(() => signInInput(scope, 0, { type: "keep_alive" }));
  assert.throws(() => signInInput(scope, 2, { type: "clipboard_read" }));
  assert.throws(() => signInInput(scope, 2, { type: "nav", action: "home" }));
  assert.throws(() =>
    signInInput({ ...scope, instanceId: "ordinary-grant" }, 2, {
      type: "keep_alive",
    }),
  );
  live = false;
  assert.throws(() =>
    signInInput(scope, 2, {
      type: "key",
      scanCode: 30,
      extended: false,
      down: true,
    }),
  );
});
test("secure attention replies match the exact scope and pending sequence without claiming delivery", () => {
  const scope = {
    leaseId: randomUUID(),
    instanceId: randomUUID(),
    consoleSessionId: 1,
  };
  const reply = {
    ...scope,
    type: "secure-attention",
    version: 1,
    scope: "windows:sign-in",
    sequence: 7,
    status: "requested",
  };
  for (const status of ["requested", "policy-unavailable", "unavailable"])
    assert.equal(
      signInAttentionReply(JSON.stringify({ ...reply, status }), scope, 7)
        ?.status,
      status,
    );
  for (const change of [
    { leaseId: randomUUID() },
    { instanceId: randomUUID() },
    { consoleSessionId: 2 },
    { sequence: 8 },
    { status: "delivered" },
    { command: "anything" },
  ])
    assert.equal(
      signInAttentionReply(JSON.stringify({ ...reply, ...change }), scope, 7),
      null,
    );
});
test("display geometry is bound to the exact worker and preserves encoded letterbox dimensions", () => {
  const scope = {
    leaseId: randomUUID(),
    instanceId: randomUUID(),
    consoleSessionId: 1,
  };
  const display = {
    type: "display",
    version: 1,
    scope: "windows:sign-in",
    ...scope,
    id: "signin-primary",
    width: 1080,
    height: 1920,
    encodedWidth: 1280,
    encodedHeight: 720,
    cursorComposited: true,
  };
  assert.equal(signInDisplay(JSON.stringify(display), scope)?.width, 1080);
  for (const changed of [
    { instanceId: randomUUID() },
    { leaseId: randomUUID() },
    { consoleSessionId: 2 },
    { scope: "desktop:control" },
    { cursorComposited: false },
    { encodedWidth: 1279 },
    { clipboard: true },
  ])
    assert.equal(
      signInDisplay(JSON.stringify({ ...display, ...changed }), scope),
      null,
    );
});

test("the computer's pointer is accepted only for this connection, within size, with its hotspot inside it", () => {
  const scope = {
    leaseId: randomUUID(),
    instanceId: randomUUID(),
    consoleSessionId: 3,
  };
  const message = (shape: unknown, overrides: Record<string, unknown> = {}) =>
    JSON.stringify({
      type: "cursor",
      version: 1,
      scope: "windows:sign-in",
      ...scope,
      shape,
      ...overrides,
    });
  const pixel = Buffer.from("not really a png").toString("base64");
  const one = { width: 1, height: 1, hotX: 0, hotY: 0, png: pixel };
  assert.deepEqual(signInCursor(message(one), scope)?.shape, one);
  assert.equal(signInCursor(message(null), scope)?.shape, null);
  // The computer's JSON has its keys in alphabetical order, so "type" is not first.
  const sorted = JSON.stringify({
    consoleSessionId: scope.consoleSessionId,
    instanceId: scope.instanceId,
    leaseId: scope.leaseId,
    scope: "windows:sign-in",
    shape: one,
    type: "cursor",
    version: 1,
  });
  assert.deepEqual(signInCursor(sorted, scope)?.shape, one);
  // Another lease, a hotspot outside the image, an oversized image or an extra field are refused.
  assert.equal(
    signInCursor(message(one, { leaseId: randomUUID() }), scope),
    null,
  );
  assert.equal(signInCursor(message({ ...one, hotX: 1 }), scope), null);
  assert.equal(signInCursor(message({ ...one, width: 129 }), scope), null);
  assert.equal(signInCursor(message(one, { extra: 1 }), scope), null);
  assert.equal(signInCursor("not json", scope), null);
  // Viewers ask for it with the strict attention message.
  const body = JSON.parse(
    signInInput({ ...scope, live: () => true }, 4, {
      type: "local_cursor",
      on: true,
    }),
  );
  assert.deepEqual(body.input, { type: "local_cursor", on: true });
});

test("the computer's reason for ending is read only for this connection and only as a known reason", () => {
  const scope = {
    leaseId: randomUUID(),
    instanceId: randomUUID(),
    consoleSessionId: 2,
  };
  const ended = (overrides: Record<string, unknown> = {}) =>
    JSON.stringify({
      consoleSessionId: scope.consoleSessionId,
      instanceId: scope.instanceId,
      leaseId: scope.leaseId,
      reason: "another-user",
      scope: "windows:sign-in",
      type: "ended",
      version: 1,
      ...overrides,
    });
  assert.equal(signInEnded(ended(), scope), "another-user");
  assert.equal(signInEnded(ended({ leaseId: randomUUID() }), scope), null);
  assert.equal(signInEnded(ended({ reason: "anything" }), scope), null);
  assert.equal(signInEnded(ended({ reason: "idle" }), scope), "idle");
  assert.equal(signInEnded(ended({ reason: "stopped" }), scope), "stopped");
  const idle = (extra: object = {}) =>
    ended({ type: "idle", reason: undefined, seconds: 60, ...extra });
  assert.equal(signInIdle(idle(), scope), 60);
  assert.equal(signInIdle(idle({ seconds: 0 }), scope), 0);
  assert.equal(signInIdle(idle({ leaseId: randomUUID() }), scope), null);
  assert.equal(signInIdle(idle({ seconds: 61 }), scope), null);
  assert.equal(signInEnded(ended({ extra: true }), scope), null);
});
