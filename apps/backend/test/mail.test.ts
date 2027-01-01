import assert from "node:assert/strict";
import { test } from "node:test";
import {
  NOTICES,
  noticeMail,
  requestedMail,
  type NoticeKind,
} from "../src/account-mail.js";
import { browserName, dayAndTime } from "../src/asked-from.js";
import { createMailer } from "../src/mail.js";
import type { Config } from "../src/config.js";

const from = { browser: "Chrome on Windows", timeZone: "America/New_York" };
const to = "sam@example.test";
/** Every link and image in the HTML, as a browser would read it. */
const links = (html: string) =>
  [...html.matchAll(/(?:href|src)="([^"]+)"/g)].map((match) =>
    match[1]!.replaceAll("&amp;", "&"),
  );

test("a requested email carries the same action and expiry in escaped HTML and plain text", () => {
  for (const kind of ["verify", "recover", "signin", "existing"] as const) {
    const url = `https://remote.example.test/#${kind}=dummy&label=<unsafe>`;
    const mail = requestedMail(kind, { to, url, minutes: 30, from });
    assert.ok(mail.text.includes(new URL(url).href));
    assert.ok(links(mail.html).includes(new URL(url).href));
    assert.ok(!mail.html.includes("<unsafe>"));
    assert.ok(!/<script|@import|url\(/i.test(mail.html));
    for (const body of [mail.text, mail.html]) {
      assert.match(body, /Chrome on Windows/);
      if (kind !== "existing")
        assert.match(body, /Works once, until \w+ \d+, \d+:\d\d [AP]M E[SD]T/);
    }
  }
  const make = (url: string, minutes?: number) => () =>
    requestedMail("verify", { to, url, minutes, from });
  assert.throws(make("javascript:alert(1)", 60));
  assert.throws(make("https://user:password@example.test", 60));
  assert.throws(make("https://example.test"));
});

test("an email about a change says what, when and where from, and its links carry no authority", () => {
  const id = "00000000-0000-4000-8000-000000000000";
  for (const kind of Object.keys(NOTICES) as NoticeKind[]) {
    const mail = noticeMail(kind, {
      id,
      to,
      origin: "https://remote.example.test",
      at: new Date("2026-12-27T00:40:00Z"),
      detail: ["<b>Passkey</b>"],
      from,
    });
    for (const body of [mail.text, mail.html]) {
      assert.match(body, /December 26, 7:40 PM EST/);
      assert.match(body, /Chrome on Windows/);
      assert.match(body, /This wasn’t me/);
    }
    assert.ok(!mail.html.includes("<b>Passkey"));
    // The one image is the same for everybody, and the id only says which change to show after signing in.
    assert.deepEqual(links(mail.html), [
      "https://remote.example.test/mail/beacon-mark-104.png",
      "https://remote.example.test/#activity",
      `https://remote.example.test/#notice=${id}`,
    ]);
  }
});

test("a browser and a time are named only when they are known", () => {
  const chrome =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
  assert.equal(browserName(chrome), "Chrome on Windows");
  assert.equal(browserName(`${chrome} Edg/143.0.0.0`), "Edge on Windows");
  assert.equal(
    browserName(
      "Mozilla/5.0 (iPhone; CPU iPhone OS 19_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/19.0 Mobile/15E148 Safari/604.1",
    ),
    "Safari on iPhone",
  );
  assert.equal(browserName("curl/8.0"), null);
  assert.equal(browserName(undefined), null);
  assert.equal(
    dayAndTime(new Date("2026-12-27T00:40:00Z"), null),
    "December 27, 12:40 AM UTC",
  );
});

test("provider receives both bodies and failures disclose status without credentials or content", async (context) => {
  const mail = {
    to: "fixture@example.test",
    ...requestedMail("verify", {
      to: "fixture@example.test",
      url: "https://remote.example.test/#verify=dummy",
      minutes: 1440,
      from,
    }),
  };
  let payload: Record<string, unknown> | undefined;
  context.mock.method(
    globalThis,
    "fetch",
    async (_url: string, options: RequestInit) => {
      payload = JSON.parse(String(options.body));
      return new Response(null, { status: 202 });
    },
  );
  const sender = createMailer({
    RESEND_API_KEY: "fixture-key-not-real",
    MAIL_FROM: "Beacon Remote <no-reply@example.test>",
  } as Config)!;
  await sender.send(mail);
  assert.equal(payload?.html, mail.html);
  assert.equal(payload?.text, mail.text);
  context.mock.method(
    globalThis,
    "fetch",
    async () => new Response("private provider error", { status: 503 }),
  );
  await assert.rejects(sender.send(mail), {
    message: "Mail provider refused (503)",
  });
});
