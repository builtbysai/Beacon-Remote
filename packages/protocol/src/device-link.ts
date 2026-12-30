import { z } from "zod";

/** The most one computer may leave for another in one visit, and the longest single message (a whole SDP fits). */
const MESSAGES = 16;
const LENGTH = 16_384;

/**
 * A computer meets another of the same account through the server (ADR 0119). The server passes the messages on and
 * understands none; each side checks the other by the key it already knows.
 */
export const deviceLinkVisit = z
  .object({
    version: z.literal(1),
    machineId: z.uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.uuid(),
    /** The order both computers got from their owner's page. */
    link: z.uuid(),
    other: z.uuid(),
    /** New whenever this side starts over; what it said before is forgotten then. */
    visit: z.uuid(),
    /** Position of the first message in `say`, so that one sent twice counts once. */
    said: z.number().int().min(0).max(1024),
    say: z
      .array(
        z
          .string()
          .max(LENGTH)
          .regex(/^[\x20-\x7e]+$/),
      )
      .max(MESSAGES),
    /** Whose messages were heard, and how many of them. */
    of: z.uuid().nullable(),
    heard: z.number().int().min(0).max(1024),
    waitMillis: z.number().int().min(0).max(20_000),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();
export type DeviceLinkVisit = z.infer<typeof deviceLinkVisit>;

/** How a copy ended, for the bell and the phone. No name of a file: the owner's page has that. */
export const deviceLinkEnd = z
  .object({
    version: z.literal(1),
    machineId: z.uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.uuid(),
    link: z.uuid(),
    other: z.uuid(),
    done: z.boolean(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();
export const deviceLinkEndMessage = (
  b: Omit<z.infer<typeof deviceLinkEnd>, "signature" | "version">,
) =>
  `beacon-remote:device-link-end:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.link}\n${b.other}\n${b.done ? "done" : "stopped"}`;

/** What the computer signs. `digest` is the hex SHA-256 of the messages, one on each line. */
export function deviceLinkMessage(
  b: Omit<DeviceLinkVisit, "signature" | "version" | "waitMillis">,
  digest: string,
): string {
  return `beacon-remote:device-link:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.link}\n${b.other}\n${b.visit}\n${b.said}\n${digest}\n${b.of ?? "none"}\n${b.heard}`;
}
