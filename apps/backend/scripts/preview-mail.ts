// Writes every email with made-up details, as HTML and as text. Sends nothing and opens no database.
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import {
  NOTICES,
  noticeMail,
  requestedMail,
  type NoticeKind,
} from "../src/account-mail.js";

if (!process.env.REMOTE_DEV_STATE_DIR)
  throw new Error("Enter the Remote workspace first");
const output = join(process.env.REMOTE_DEV_STATE_DIR, "mail-previews");
await mkdir(output, { recursive: true });
const origin = process.argv[2] ?? "https://remote.example.test";
const from = { browser: "Chrome on Windows", timeZone: "America/New_York" };
const to = "sam@example.test";
const save = async (
  name: string,
  mail: { subject: string; html: string; text: string },
) => {
  await writeFile(join(output, `${name}.html`), mail.html);
  await writeFile(
    join(output, `${name}.txt`),
    `Subject: ${mail.subject}\n\n${mail.text}`,
  );
};
for (const [kind, minutes] of [
  ["verify", 1440],
  ["recover", 30],
  ["signin", 15],
  ["existing", undefined],
] as const)
  await save(
    kind,
    requestedMail(kind, {
      to,
      url: `${origin}/#preview=not-a-valid-token`,
      minutes,
      from,
    }),
  );
const details: Partial<Record<NoticeKind, string[]>> = {
  "passkey-added": ["Passkey “Windows, Chrome”"],
  "passkey-removed": ["Passkey “Windows, Chrome”"],
  "google-connected": ["sam@gmail.example"],
  "browser-approved": ["New browser: iPhone, Safari", "Computers: Studio PC"],
  "helper-added": ["jordan@example.test", "Can see and control Studio PC"],
  "computer-added": ["Studio PC"],
  "computer-removed": ["Studio PC"],
};
for (const kind of Object.keys(NOTICES) as NoticeKind[])
  await save(
    kind,
    noticeMail(kind, {
      id: "00000000-0000-4000-8000-000000000000",
      to,
      origin,
      at: new Date(),
      detail: details[kind] ?? [],
      from: kind === "computer-added" ? { ...from, browser: null } : from,
    }),
  );
for (const [name, tone, title, body] of [
  [
    "operations",
    "alert",
    "2 server checks are failing.",
    "The site is not answering ready.\nThe backend container is not running and healthy.\nSince December 26, 7:35 PM UTC\nPassing: web, database, disk\n\nYou get one more email when everything passes again.",
  ],
  [
    "operations-recovered",
    "go",
    "The server is back to normal.",
    "Every check passes again.\nIt lasted 25 minutes.\n\nThere is nothing to do.",
  ],
] as const) {
  const made = spawnSync(
    process.platform === "win32" ? "python" : "python3",
    [
      fileURLToPath(
        new URL(
          "../../../infrastructure/oracle/render-alert.py",
          import.meta.url,
        ),
      ),
      "Beacon Remote <fixture@example.test>",
      "owner@example.test",
      `Beacon Remote server: ${title.replace(/\.$/, "").toLowerCase()}`,
      tone,
      title,
      `${origin}/mail/beacon-mark-104.png`,
    ],
    { input: body, encoding: "utf8" },
  );
  if (made.status !== 0) throw new Error("Operational preview renderer failed");
  await save(
    name,
    JSON.parse(made.stdout) as { subject: string; html: string; text: string },
  );
}
console.log(`Email previews with made-up details written to ${output}`);
