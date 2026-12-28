import assert from "node:assert/strict";
import { test } from "node:test";
import Fastify from "fastify";
import { registerContact } from "../src/contact.js";
import type { Mail } from "../src/mail.js";

test("the contact form mails the operator, answers go to the sender, and failures are told", async () => {
  const origin = "https://remote.example.test";
  const sent: Mail[] = [];
  let broken = false;
  const app = Fastify();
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
  broken = true;
  assert.equal((await post(good)).statusCode, 503);
  await app.close();
});
