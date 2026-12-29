import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import {
  sshCommand,
  sshName,
  sshTargets,
  validSsh,
} from "../src/ssh-targets.js";

const store = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => void store.set(key, value),
  },
});
beforeEach(() => store.clear());
const pi = { user: "pi", host: "192.168.1.20", port: 22 };

test("nothing but an address can reach the shell", () => {
  assert.equal(sshCommand(pi), "ssh -p 22 pi@192.168.1.20");
  assert.equal(
    sshCommand({ user: "root", host: "fe80::1", port: 2222 }),
    "ssh -p 2222 root@fe80::1",
  );
  for (const bad of [
    { ...pi, user: "-oProxyCommand=calc" },
    { ...pi, host: "-oProxyCommand=calc" },
    { ...pi, host: "nas;calc" },
    { ...pi, host: "nas\rcalc" },
    { ...pi, host: "$(calc)" },
    { ...pi, user: "a b" },
    { ...pi, user: "" },
    { ...pi, port: 0 },
    { ...pi, port: Number.NaN },
  ]) {
    assert.equal(validSsh(bad), false);
    assert.throws(() => sshCommand(bad));
  }
});

test("the last devices are kept for each computer, and what is stored is not trusted", () => {
  for (let n = 1; n <= 7; n++)
    sshTargets.remember("pc", { ...pi, host: `nas-${n}` });
  sshTargets.remember("pc", { ...pi, host: "nas-6" });
  assert.deepEqual(
    sshTargets.list("pc").map((target) => target.host),
    ["nas-6", "nas-7", "nas-5", "nas-4", "nas-3"],
  );
  sshTargets.forget("pc", { ...pi, host: "nas-7" });
  assert.equal(sshTargets.list("pc").length, 4);
  assert.deepEqual(sshTargets.list("other"), []);
  assert.equal(sshName({ ...pi, port: 2222 }), "pi@192.168.1.20:2222");
  store.set(
    "beacon-remote:ssh:pc",
    JSON.stringify([{ ...pi, host: "x;calc" }, null, 3, pi]),
  );
  assert.deepEqual(sshTargets.list("pc"), [pi]);
  store.set("beacon-remote:ssh:pc", "{");
  assert.deepEqual(sshTargets.list("pc"), []);
});
