import assert from "node:assert/strict";
import { test } from "node:test";
import Fastify from "fastify";
import { registerContact } from "../src/contact.js";
import type { Mail } from "../src/mail.js";

test("the contact form mails the operator, answers go to the sender, and failures are told", async () => {
  const origin = "https://remote.example.test";
  const sent: Mail[] = [];
  let broken = false;
  const app = Fastify({ bodyLimit: 4096 });
  registerContact(
    app,
    {
      send: async (mail) => {
        if (broken) throw new Error("down");
        sent.push(mail);
      },
    },
    "operator@example.test",
    (request) => request.headers.origin === origin,
  );
  const post = (payload: object, from = origin) =>
    app.inject({
      method: "POST",
      url: "/api/contact",
      headers: { origin: from },
      payload,
    });
  const good = {
    topic: "problem",
    email: "ann@example.test",
    message: "No sound\r\nBcc: other@example.test",
  };
  assert.equal((await post(good, "https://attacker.test")).statusCode, 403);
  assert.equal((await post({ ...good, email: "x" })).statusCode, 400);
  assert.equal((await post({ ...good, message: " " })).statusCode, 400);
  assert.equal(
    (await post({ ...good, to: "me@example.test" })).statusCode,
    400,
  );
  // A program that fills in the hidden field is told the same, and nothing is sent.
  assert.equal((await post({ ...good, website: "spam" })).statusCode, 202);
  assert.equal(sent.length, 0);
  const answer = await post(good);
  assert.equal(answer.statusCode, 202);
  assert.ok(!answer.body.includes("operator"));
  assert.equal(sent[0]!.to, "operator@example.test");
  assert.equal(sent[0]!.replyTo, "ann@example.test");
  assert.equal(sent[0]!.subject, "Problem: No sound Bcc: other@example.test");
  assert.match(sent[0]!.html!, /New support request/);
  assert.match(sent[0]!.html!, /No sound<br>Bcc: other@example.test/);
  assert.match(sent[0]!.html!, /has not been verified/);
  assert.ok(!sent[0]!.html!.includes("operator@example.test"));
  assert.ok(!sent[0]!.html!.includes(">Details<"));
  assert.match(sent[0]!.text, /No sound\r\nBcc: other@example.test/);
  // The longest message the form takes fits, also in a script that needs two bytes a character.
  assert.equal(
    (await post({ ...good, message: "é".repeat(4000) })).statusCode,
    202,
  );
  broken = true;
  assert.equal((await post(good)).statusCode, 503);
  await app.close();
});

test("support request HTML escapes all submitted fields and preserves message lines", async () => {
  const app = Fastify();
  const sent: Mail[] = [];
  registerContact(
    app,
    {
      send: async (mail) => {
        sent.push(mail);
      },
    },
    "operator@example.test",
    () => true,
  );
  const result = await app.inject({
    method: "POST",
    url: "/api/contact",
    payload: {
      topic: "question",
      email: "sam@example.test",
      message:
        'Does Beacon work with two monitors?\n<img src="https://attacker.test/pixel"> & <script>alert(1)</script>',
      details: "<button>Chrome & Windows</button>\nhttps://attacker.test",
    },
  });
  assert.equal(result.statusCode, 202);
  assert.equal(sent.length, 1);
  const mail = sent[0]!;
  assert.equal(mail.replyTo, "sam@example.test");
  assert.equal(mail.to, "operator@example.test");
  assert.match(mail.html!, /Does Beacon work with two monitors\?<br>&lt;img/);
  assert.match(mail.html!, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
  assert.match(
    mail.html!,
    /&lt;button&gt;Chrome &amp; Windows&lt;\/button&gt;/,
  );
  assert.deepEqual(
    [...mail.html!.matchAll(/<img\b[^>]*src="([^"]+)"/g)].map((m) => m[1]),
    ["https://remote.builtbysai.com/mail/beacon-mark-104.png"],
  );
  assert.ok(!/<a\s|<script|<button/i.test(mail.html!));
  assert.match(
    mail.text,
    /From: sam@example.test \(typed by the sender, not checked\)/,
  );
  assert.match(
    mail.text,
    /Details: <button>Chrome & Windows<\/button> https:\/\/attacker.test/,
  );
  await app.close();
});
