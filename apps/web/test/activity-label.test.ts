import assert from "node:assert/strict";
import test from "node:test";
import { WARNING_ACTIONS } from "@beacon-remote/protocol";
import {
  activityLabel,
  isWarning,
  readableAction,
} from "../src/AccountPanels.js";

test("current backend events read as plain words, never as internal names", () => {
  for (const action of [
    "signin.wake.requested",
    "signin.lease.requested",
    "signin.handoff.connected",
    "machine.uninstalled",
    "machine.restart.requested",
    "account.exported",
    "support.link.claimed",
  ]) {
    const label = activityLabel(action);
    assert.notEqual(label, action);
    assert.doesNotMatch(label, /[._]/);
  }
  assert.equal(
    activityLabel("signin.wake.requested"),
    "Password prompt brought up",
  );
});

test("every warning has its own words, and ordinary activity is not a warning", () => {
  for (const action of WARNING_ACTIONS) {
    assert.equal(isWarning(action), true);
    assert.notEqual(activityLabel(action), readableAction(action), action);
  }
  assert.equal(isWarning("desktop.view.requested"), false);
});

test("an event the page does not know yet still reads as words", () => {
  assert.equal(
    readableAction("machine.future_thing:view"),
    "Machine future thing view",
  );
  assert.equal(readableAction(""), "Activity");
});

test("a row about this account's browsers or team is about the account, not a device", async () => {
  const { subject } = await import("../src/AccountPanels.js");
  const row = (action: string) => ({
    id: "1",
    action,
    occurredAt: "2026-12-31T00:00:00Z",
    machineName: null,
  });
  assert.equal(subject(row("browser.added")), "Your account");
  assert.equal(subject(row("team.member.added")), "Your account");
  assert.equal(subject(row("account.exported")), "Your account");
  assert.equal(
    subject({ ...row("desktop.view.accepted"), machineName: "Studio" }),
    "Studio",
  );
});
