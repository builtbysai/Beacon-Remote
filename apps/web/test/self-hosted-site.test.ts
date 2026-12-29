import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const read = (path: string) =>
  readFile(new URL(`../../../${path}`, import.meta.url), "utf8");

// The self-hosted site is not built or opened by any other check, so it falls behind without anybody seeing it.
test("a self-hosted site allows what the live one allows", async () => {
  const live = await read("infrastructure/oracle/Caddyfile");
  const own = await read("deploy/self-hosted/Caddyfile");
  for (const rule of [
    /Content-Security-Policy ".+"/,
    /Permissions-Policy ".+"/,
    /try_files .+/,
  ]) {
    assert.ok(live.match(rule), `the live site has ${rule}`);
    assert.equal(own.match(rule)?.[0].trim(), live.match(rule)?.[0].trim());
  }
});

test("a self-hosted site is built from the same files as the live one", async () => {
  const build = (text: string) =>
    text
      .slice(0, text.indexOf("FROM caddy"))
      .split("\n")
      .filter((line) => /^(FROM|COPY|RUN) /.test(line));
  const live = build(await read("infrastructure/oracle/Dockerfile.web"));
  assert.ok(live.length > 5);
  assert.deepEqual(
    build(await read("deploy/self-hosted/Dockerfile.web")),
    live,
  );
});
