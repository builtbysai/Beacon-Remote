import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import {
  copyComputers,
  copyLine,
  deliver,
  learn,
  order,
  place,
  toPlace,
  waitingHalves,
} from "../src/device-copies.js";
import { type DeviceCopy, DriveClient } from "../src/drive-client.js";

const kept = new Map<string, string>();
let full = false;
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => {
      if (full) throw new Error("full");
      kept.set(key, value);
    },
  },
});
beforeEach(() => {
  kept.clear();
  full = false;
});

/** A computer that answers as the app does. */
function computer(id: string, refuse?: string) {
  const got: Record<string, unknown>[] = [];
  const copies: DeviceCopy[] = [];
  const state = () => ({
    type: "copies" as const,
    on: true,
    machine: id,
    key: `key-${id}`,
    copies: [...copies],
  });
  const client: DriveClient = new DriveClient({
    open: true,
    send(text) {
      const command = JSON.parse(text);
      got.push(command);
      if (command.op === "copy" && !refuse)
        copies.push({
          link: command.link,
          sends: command.sends,
          other: command.other,
          state: "waiting",
          name: "",
          sent: 0,
          size: 0,
        });
      const reply = refuse ? { type: "refused", reason: refuse } : state();
      queueMicrotask(() => client.receive(JSON.stringify(reply)));
    },
  });
  return { client, got, state };
}

test("each computer gets its own half, with the other's key, and only once", async () => {
  const [a, b] = [computer("a"), computer("b")];
  learn(a.state(), "Desk");
  learn(b.state(), "Laptop");
  const to = copyComputers().find((one) => one.id === "b")!;
  await order(a.client, a.state(), to, ["docs", "plan.txt"]);
  const { link, ...first } = a.got[0]!;
  assert.deepEqual(first, {
    op: "copy",
    sends: true,
    other: "b",
    otherKey: "key-b",
    path: ["docs", "plan.txt"],
  });
  // Another computer that is opened meanwhile learns nothing of it.
  const c = computer("c");
  await deliver(c.client, c.state());
  assert.equal(c.got.length, 0);
  const halves = waitingHalves();
  assert.equal(
    copyLine(a.state().copies[0]!, copyComputers(), halves),
    "Open Laptop once to start",
  );
  await deliver(b.client, b.state());
  // No path and no name: it goes where every sent file goes.
  assert.deepEqual(b.got, [
    { op: "copy", link, sends: false, other: "a", otherKey: "key-a" },
  ]);
  assert.deepEqual(waitingHalves(), []);
  await deliver(b.client, b.state());
  assert.equal(b.got.length, 1);
});

test("a half is not begun when it cannot be kept, nor left behind when refused", async () => {
  const to = { id: "b", key: "key-b", name: "Laptop" };
  full = true;
  const a = computer("a");
  await assert.rejects(order(a.client, a.state(), to, ["x"]));
  assert.equal(a.got.length, 0);
  full = false;
  const no = computer("a", "copies-off");
  await assert.rejects(order(no.client, no.state(), to, ["x"]));
  assert.deepEqual(waitingHalves(), []);
  // The receiver has no room now: its half waits for the next time.
  await order(a.client, a.state(), to, ["x"]);
  const b = computer("b", "copies-full");
  await assert.rejects(deliver(b.client, { ...b.state() }));
  assert.equal(waitingHalves().length, 1);
  assert.equal(waitingHalves(Date.now() + 25 * 60 * 60 * 1000).length, 0);
});

test("a computer with copies off is no longer offered", () => {
  const a = computer("a");
  learn(a.state(), "Desk");
  learn({ ...a.state(), on: false }, "Desk");
  assert.deepEqual(copyComputers(), []);
});

test("a copy whose folder is chosen there waits for the choice, also after a refusal", async () => {
  const [a, b] = [computer("a"), computer("b")];
  learn(a.state(), "Desk");
  learn(b.state(), "Laptop");
  const to = copyComputers().find((one) => one.id === "b")!;
  await order(a.client, a.state(), to, ["docs", "plan.txt"], true);
  await deliver(b.client, b.state());
  assert.equal(b.got.length, 0);
  assert.deepEqual(
    toPlace("b").map((half) => half.choose),
    ["plan.txt"],
  );
  assert.deepEqual(toPlace("a"), []);
  assert.equal(
    copyLine(a.state().copies[0]!, copyComputers(), waitingHalves()),
    "Open Files on Laptop and choose a folder",
  );
  const no = computer("b", "read-only");
  await assert.rejects(place(no.client, no.state(), ["trip"]));
  assert.equal(toPlace("b").length, 1);
  await place(b.client, b.state(), ["trip"]);
  assert.deepEqual(b.got[0]!.path, ["trip"]);
  assert.deepEqual(waitingHalves(), []);
});

test("a phone is asked to let the person pick the file, and the other device gets its half as usual", async () => {
  const [phone, desk] = [computer("phone"), computer("desk")];
  learn(desk.state(), "Desk");
  const to = copyComputers().find((one) => one.id === "desk")!;
  await order(phone.client, phone.state(), to, null);
  const { link, ...asked } = phone.got[0]!;
  assert.deepEqual(asked, {
    op: "copy",
    sends: true,
    other: "desk",
    otherKey: "key-desk",
    pick: true,
  });
  assert.equal(
    copyLine(
      { ...phone.state().copies[0]!, state: "choose" },
      copyComputers(),
      waitingHalves(),
    ),
    "Choose the file on the phone for Desk",
  );
  await deliver(desk.client, desk.state());
  assert.deepEqual(desk.got, [
    { op: "copy", link, sends: false, other: "phone", otherKey: "key-phone" },
  ]);
});
