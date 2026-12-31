// "Contact us": a message from the website goes to the operator by email, and an answer goes straight back to the
// sender (reply-to). Nothing is kept here: when it cannot be sent, the page says so and still has the text. The address
// it goes to is never told to the page. Anybody can write, so messages are limited per address and per day.
import type { FastifyInstance, FastifyRequest } from "fastify";
import { z } from "zod";
import type { Mailer } from "./mail.js";
import { supportRequestHtml } from "./support-request-mail.js";

const MOST_PER_DAY = 100;
const TOPICS = {
  question: "Question",
  problem: "Problem",
  idea: "Idea",
} as const;

const message = z
  .object({
    topic: z.enum(["question", "problem", "idea"]),
    email: z.email().max(254),
    message: z.string().trim().min(5).max(4000),
    /** Browser and page, only when the sender leaves that box ticked. */
    details: z.string().max(400).optional(),
    /** A field people do not see; programs that fill in every field do. */
    website: z.string().max(200).optional(),
  })
  .strict();

const oneLine = (text: string) =>
  // eslint-disable-next-line no-control-regex
  text.replace(/[\u0000-\u001f\u007f]+/g, " ").trim();

export function registerContact(
  app: FastifyInstance,
  mailer: Mailer | null,
  to: string | undefined,
  sameOrigin: (request: FastifyRequest) => boolean,
) {
  let day = "";
  let sent = 0;
  app.post(
    "/api/contact",
    // Room for the longest message the form takes, in any script (up to four bytes a character).
    {
      config: { rateLimit: { max: 5, timeWindow: "1 hour" } },
      bodyLimit: 24_576,
    },
    async (request, reply) => {
      if (!sameOrigin(request))
        return reply.code(403).send({ error: "Origin rejected" });
      const parsed = message.safeParse(request.body);
      if (!parsed.success)
        return reply.code(400).send({ error: "Invalid message" });
      const { topic, email, details, website } = parsed.data;
      // Told the same as everybody, so it learns nothing.
      if (website) return reply.code(202).send({ ok: true });
      const today = new Date().toISOString().slice(0, 10);
      if (today !== day) {
        day = today;
        sent = 0;
      }
      if (!mailer || !to || sent >= MOST_PER_DAY)
        return reply.code(503).send({ error: "Could not be sent" });
      sent++;
      const first = oneLine(parsed.data.message).slice(0, 60);
      const subject = `${TOPICS[topic]}: ${first}`;
      try {
        await mailer.send({
          to,
          replyTo: email,
          subject,
          html: supportRequestHtml({
            subject,
            message: parsed.data.message,
            email,
            details: details ? oneLine(details) : undefined,
          }),
          text: [
            parsed.data.message,
            "",
            "--",
            `From: ${email} (typed by the sender, not checked)`,
            ...(details ? [`Details: ${oneLine(details)}`] : []),
            "Sent with the contact form of Beacon Remote. Reply to answer.",
          ].join("\n"),
        });
      } catch {
        sent--;
        return reply.code(503).send({ error: "Could not be sent" });
      }
      return reply.code(202).send({ ok: true });
    },
  );
}
