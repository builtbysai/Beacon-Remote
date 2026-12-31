import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { generateKeyPairSync } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";

test("a signed release is refused without the signing certificate folder", () => {
  const dir = mkdtempSync(join(tmpdir(), "beacon-publish-"));
  try {
    const commit = "0123456789abcdef";
    const zip = join(dir, `BeaconRemoteDevelopment-${commit}.zip`);
    const exe = join(dir, `BeaconRemoteSetup-${commit}.exe`);
    const apk = join(dir, `BeaconRemoteHost-${commit}.apk`);
    const deb = join(dir, `beacon-remote_${commit}_amd64.deb`);
    for (const file of [zip, exe, apk, deb]) writeFileSync(file, "fixture");
    const key = join(dir, "key.pem");
    writeFileSync(
      key,
      generateKeyPairSync("ed25519").privateKey.export({
        type: "pkcs8",
        format: "pem",
      }),
    );
    const run = (...args) =>
      spawnSync(
        process.execPath,
        [
          resolve(import.meta.dirname, "publish-download.mjs"),
          zip,
          join(dir, "out"),
          ...args,
        ],
        { encoding: "utf8" },
      );
    const signed = run(key, exe, "", apk, "a".repeat(64), deb);
    assert.notEqual(signed.status, 0);
    assert.match(signed.stderr, /signing certificate folder/);
    // An unsigned manifest for a local look needs no certificate.
    const local = run();
    assert.equal(local.status, 0, local.stderr);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
