import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { MAIL_LOGO } from "../src/statement-mail.js";

const root = new URL("../../../", import.meta.url);

// Every email shows one image. It is drawn at 52 px at most, so it is made for that and no larger, and its folder is
// cached for a year so a mail opened again shows it at once.
test("the logo emails show is small, right-sized and cached for a year", async () => {
  const png = await readFile(new URL(`apps/web/public${MAIL_LOGO}`, root));
  assert.equal(png.subarray(1, 4).toString("latin1"), "PNG");
  // Width and height, from the image header.
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [104, 104]);
  assert.ok(png.length <= 2500, `${png.length} bytes`);
  for (const caddy of [
    "infrastructure/oracle/Caddyfile",
    "deploy/self-hosted/Caddyfile",
  ]) {
    const config = await readFile(new URL(caddy, root), "utf8");
    assert.match(
      config,
      /@mail path \/mail\/\*\s+handle @mail \{[^}]*Cache-Control "public, max-age=31536000, immutable"/,
      caddy,
    );
  }
});
