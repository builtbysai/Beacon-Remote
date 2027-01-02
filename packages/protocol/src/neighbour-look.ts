// A neighbour that looks (ADR 0128): another of the owner's computers on the same network says whether a gone one still
// answers there. The answer names no address and nothing else of that network.
import { z } from "zod";

/** "answers": its network card answered just now; "silent": it was known there and did not answer; "unknown": not seen. */
export const lookAnswer = z.enum(["answers", "silent", "unknown"]);
export type LookAnswer = z.infer<typeof lookAnswer>;

export const lookAnswered = z
  .object({
    version: z.literal(1),
    machineId: z.uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.uuid(),
    look: z.uuid(),
    answer: lookAnswer,
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();
export type LookAnswered = z.infer<typeof lookAnswered>;
export const lookAnsweredMessage = (
  b: Omit<LookAnswered, "signature" | "version">,
) =>
  `beacon-remote:look-answer:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.look}\n${b.answer}`;

/** What the owner's page reads about the latest question for one computer. */
export type Look = {
  via: string;
  answer: LookAnswer | null;
  /** When it was asked. */
  at: string;
  /** No answer came in time. */
  late: boolean;
};
