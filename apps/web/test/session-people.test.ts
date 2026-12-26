import assert from "node:assert/strict";
import test from "node:test";
import {
  driverLine,
  ownConnection,
  steps,
  type Person,
} from "../src/session-people.js";

const person = (id: string, more: Partial<Person> = {}): Person => ({
  id,
  name: `${id}@example.test`,
  owner: false,
  you: false,
  mayControl: true,
  connected: true,
  driving: false,
  asking: false,
  ...more,
});
const labels = (view: Parameters<typeof steps>[0], of: Person, own?: Person) =>
  steps(view, of, own).map((step) => step.label);

test("each person is offered only what they may do about control", () => {
  const owner = person("owner", { owner: true, you: true, driving: true });
  const helper = person("helper");
  const watcher = person("watcher", { mayControl: false });
  const people = [owner, helper, watcher];
  const managed = { mayManage: true, people };
  assert.equal(ownConnection(managed), owner);
  assert.equal(ownConnection(managed, "helper"), helper);
  assert.deepEqual(labels(managed, owner, owner), []);
  assert.deepEqual(labels(managed, helper, owner), ["Give control", "Remove"]);
  assert.deepEqual(labels(managed, watcher, owner), ["Remove"]);
  const plain = { mayManage: false, people };
  assert.deepEqual(labels(plain, helper, helper), ["Ask for control"]);
  assert.deepEqual(labels(plain, owner, helper), []);
  assert.deepEqual(labels(plain, watcher, watcher), []);
  const free = {
    mayManage: false,
    people: [person("owner", { owner: true }), helper],
  };
  assert.deepEqual(labels(free, helper, helper), ["Take control"]);
  assert.equal(driverLine(people, owner), "You have the mouse and keyboard");
  assert.equal(
    driverLine(people, helper),
    "owner@example.test has the mouse and keyboard",
  );
  assert.equal(
    driverLine(free.people, helper),
    "Nobody has the mouse and keyboard",
  );
});
