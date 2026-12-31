import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";

const root = resolve(import.meta.dirname, "..");
const denied = (text) =>
  new Set(
    text
      .split("\n")
      .filter((line) => line.startsWith("denied-peer-ip="))
      .map((line) => line.trim()),
  );

test("a self-hosted relay refuses the same private and reserved ranges as ours", () => {
  const oracle = denied(
    readFileSync(
      join(root, "infrastructure/oracle/remote-turn/turnserver.conf"),
      "utf8",
    ),
  );
  const script = readFileSync(
    join(root, "deploy/self-hosted/beaconctl"),
    "utf8",
  );
  assert.deepEqual(denied(script), oracle);
});

test("an existing self-hosted relay gets the ranges it lacks, once", () => {
  const dir = mkdtempSync(join(tmpdir(), "beacon-turn-"));
  try {
    const old = [
      "static-auth-secret=fixture-not-real",
      "denied-peer-ip=10.0.0.0-10.255.255.255",
      "denied-peer-ip=127.0.0.0-127.255.255.255",
      "",
    ].join("\n");
    const conf = join(dir, "secrets/turnserver.conf");
    mkdirSync(join(dir, "secrets"));
    writeFileSync(conf, old);
    // The script works in its own folder, so a copy runs against this one.
    copyFileSync(
      join(root, "deploy/self-hosted/beaconctl"),
      join(dir, "beaconctl"),
    );
    // `help` only prints; the upgrade step at the top runs first. `docker` is absent here, which the step tolerates.
    const run = () =>
      spawnSync("bash", [join(dir, "beaconctl"), "help"], {
        cwd: dir,
        encoding: "utf8",
        env: { ...process.env, PATH: "/usr/bin:/bin" },
      });
    run();
    const once = readFileSync(conf, "utf8");
    for (const range of [
      "192.0.0.0-192.0.0.255",
      "198.18.0.0-198.19.255.255",
      "240.0.0.0-255.255.255.255",
      "::1",
      "fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
      "fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    ])
      assert.ok(once.includes(`denied-peer-ip=${range}\n`), range);
    assert.ok(once.startsWith(old));
    run();
    assert.equal(readFileSync(conf, "utf8"), once);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
