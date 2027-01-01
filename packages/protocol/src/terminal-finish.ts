// A terminal that finishes its work after a disconnect (ADR 0080, item 9). The computer asks whether it may go on, and
// says how it ended. Neither message carries anything that was typed or shown.
import { z } from "zod";

/** The longest a terminal may run on alone, and how long unless the person chose. */
export const TERMINAL_FINISH_MAX_MINUTES = 120;
export const TERMINAL_FINISH_DEFAULT_MINUTES = 30;

const signed = {
  version: z.literal(1),
  machineId: z.uuid(),
  timestamp: z.number().int().positive(),
  nonce: z.uuid(),
  /** The connection that opened the terminal. */
  lease: z.uuid(),
  signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
};

export const terminalLinger = z
  .object({
    ...signed,
    /** When it ends at the latest, by the computer's clock. */
    untilMillis: z.number().int().positive(),
  })
  .strict();
export type TerminalLinger = z.infer<typeof terminalLinger>;
export const terminalLingerMessage = (
  b: Omit<TerminalLinger, "signature" | "version">,
) =>
  `beacon-remote:terminal-linger:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.lease}\n${b.untilMillis}`;

/** How a terminal that ran alone ended. */
export const terminalEnd = z.enum([
  "finished",
  "limit",
  "stopped",
  "offline",
  "refused",
  "failed",
]);
export type TerminalEnd = z.infer<typeof terminalEnd>;

export const terminalEnded = z
  .object({
    ...signed,
    how: terminalEnd,
    /** The shell's exit code, when it finished by itself. */
    code: z.number().int().min(-2147483648).max(4294967295).nullable(),
  })
  .strict();
export type TerminalEnded = z.infer<typeof terminalEnded>;
export const terminalEndedMessage = (
  b: Omit<TerminalEnded, "signature" | "version">,
) =>
  `beacon-remote:terminal-ended:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.lease}\n${b.how}\n${b.code ?? "none"}`;
