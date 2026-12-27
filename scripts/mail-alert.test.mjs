import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { test } from "node:test";
import { join, resolve } from "node:path";

test("health alert renderer preserves all diagnostics and escapes HTML/JSON without sending", () => {
  const text =
    'Disk > 85%\nHost "fixture" <script>invalid</script>\nTab:\there\nRecovery details & quota status.';
  const result = spawnSync(
    process.platform === "win32" ? "python" : "python3",
    [
      resolve(import.meta.dirname, "../infrastructure/oracle/render-alert.py"),
      "Beacon Remote <fixture@example.test>",
      "owner@example.test",
      "Beacon Remote: disk needs attention",
      "alert",
      "The disk is <full>.",
      "https://remote.example.test/beacon-mark-192.png",
    ],
    { input: text, encoding: "utf8" },
  );
  assert.equal(result.status, 0, result.stderr);
  const mail = JSON.parse(result.stdout);
  assert.ok(mail.text.includes(text));
  assert.ok(mail.html.includes("The disk is &lt;full&gt;."));
  assert.equal(mail.subject, "Beacon Remote: disk needs attention");
  assert.match(mail.html, /&lt;script&gt;invalid&lt;\/script&gt;/);
  assert.ok(!mail.html.includes("<script>"));
  assert.ok(mail.html.includes("Recovery details &amp; quota status."));
  assert.deepEqual(mail.to, ["owner@example.test"]);
});

test("checks that fail together are one incident: told once, again when another joins, daily, and once when over", (context) => {
  const windows = process.platform === "win32";
  const bash = windows ? "C:/Program Files/Git/bin/bash.exe" : "bash";
  if (spawnSync(bash, ["--version"]).status !== 0) {
    context.skip("needs bash");
    return;
  }
  const root = mkdtempSync(join(tmpdir(), "beacon-health-"));
  const [state, outbox] = ["state", "outbox"].map((name) =>
    mkdtempSync(join(root, name)),
  );
  let now = 1_798_300_000;
  const subjects = () =>
    readdirSync(outbox)
      .sort()
      .map((name) => JSON.parse(readFileSync(join(outbox, name), "utf8")));
  const run = (failing, python = windows ? "python" : "python3") => {
    const result = spawnSync(
      bash,
      [
        resolve(
          import.meta.dirname,
          "../infrastructure/oracle/beacon-remote-health.sh",
        ).replaceAll("\\", "/"),
      ],
      {
        encoding: "utf8",
        env: {
          ...process.env,
          HEALTH_SIMULATE: failing,
          HEALTH_STATE_DIR: state.replaceAll("\\", "/"),
          HEALTH_OUTBOX: outbox.replaceAll("\\", "/"),
          HEALTH_NOW: String(now),
          HEALTH_PYTHON: python,
        },
      },
    );
    assert.equal(result.status, 0, result.stderr);
    now += 300;
    return subjects().length;
  };
  try {
    assert.equal(run("site"), 0, "one failure alone is a restart");
    assert.equal(run("none"), 0);
    assert.equal(run("site backend"), 0);
    assert.equal(run("site backend", "no-such-program"), 0, "not sent");
    assert.equal(run("site backend"), 1, "tried again, and one for both");
    assert.match(subjects()[0].subject, /2 server checks are failing/);
    assert.match(subjects()[0].text, /Passing: web, database/);
    assert.equal(run("site backend"), 1);
    assert.equal(run("site disk"), 1);
    assert.equal(run("site disk"), 2, "another check joined");
    assert.equal(run("site"), 2, "partly better is not news");
    now += 86_400;
    assert.equal(run("site"), 3, "once a day");
    assert.equal(run("none"), 4);
    assert.match(subjects()[3].subject, /back to normal/);
    assert.match(subjects()[3].text, /It lasted 24 hours/);
    assert.equal(run("none"), 4);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
