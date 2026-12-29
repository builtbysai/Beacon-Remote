import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

test("every library in the site is named with its license", () => {
  const read = (path: string) =>
    readFileSync(new URL(path, import.meta.url), "utf8");
  const { dependencies } = JSON.parse(read("../package.json")) as {
    dependencies: Record<string, string>;
  };
  const said = read("../public/licenses.txt");
  for (const [name, version] of Object.entries(dependencies)) {
    if (name.startsWith("@beacon-remote/")) continue;
    assert.ok(said.includes(`\n${name}\n`), name);
    // The Mozilla license asks for the source of exactly this version.
    if (name === "@novnc/novnc") assert.ok(said.includes(`/tree/v${version}`));
  }
});
