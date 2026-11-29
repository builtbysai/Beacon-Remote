#!/usr/bin/env node
// A screenshot tour of the main journeys against the lab fixture, for a friction review: the computer list, a
// computer's details, connecting to the lab laptop, and the one view's tools. Uses the lab session (no password is
// typed or shown) and an isolated headless Chrome. Screenshots go to the folder given.
//
//   node scripts/lab/tour.mjs OUT_DIR [--phone]
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { openViewer } from "../acceptance/viewer.mjs";

const out = process.argv[2];
if (!out) {
  console.error("Usage: tour.mjs OUT_DIR [--phone]");
  process.exit(2);
}
await mkdir(out, { recursive: true });
const state = process.env.REMOTE_DEV_STATE_DIR;
const session = JSON.parse(
  await readFile(join(state, "lab-development", "session.json"), "utf8"),
);
const phone = process.argv.includes("--phone");
const viewer = await openViewer({
  origin: session.origin,
  cookie: session.cookie,
  headless: true,
});
const { command, evaluate, goto } = viewer;
if (phone)
  await command("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 2,
    mobile: true,
  });
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let step = 0;
const shot = async (name) => {
  const { result } = await command("Page.captureScreenshot", { format: "png" });
  const file = join(out, `${String(++step).padStart(2, "0")}-${name}.png`);
  await writeFile(file, Buffer.from(result.data, "base64"));
  const buttons = await evaluate(
    `[...document.querySelectorAll("button, a")].filter((e) => e.offsetParent).map((e) => e.textContent.trim()).filter(Boolean).slice(0, 40)`,
  );
  console.log(`${file}\n  visible actions: ${buttons.join(" | ")}`);
};
try {
  await goto(`${session.origin}/#computers`);
  await pause(3000);
  await shot("computers");
  // A computer's own page, when the list links to one.
  const opened = await evaluate(
    `(() => { const name = [...document.querySelectorAll("a, button")].find((e) => e.textContent.includes("SURFIENA-TEST") && !e.textContent.includes("Connect")); if (!name) return false; name.click(); return true; })()`,
  );
  if (opened) {
    await pause(2000);
    await shot("computer");
    await goto(`${session.origin}/#computers`);
    await pause(2000);
  }
  await evaluate(
    `(() => { const c = [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Connect"); if (c) c.click(); return Boolean(c); })()`,
  );
  await pause(9000);
  await shot("connecting");
  await pause(6000);
  await shot("connected");
  // The More / settings surfaces, if present.
  await goto(`${session.origin}/#settings`);
  await pause(2000);
  await shot("settings");
} finally {
  await viewer.close().catch(() => {});
}
