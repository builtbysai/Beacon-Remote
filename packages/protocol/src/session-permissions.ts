import { z } from "zod";

export const sessionPermission = z.enum([
  "control",
  "files",
  "audio",
  "recording",
  "drive",
  "print",
  "clipboard",
  "ui_tree",
]);
export type SessionPermission = z.infer<typeof sessionPermission>;

/** What the owner can withhold from one person (ADR 0077). Control is apart: it is the person's role. */
export const personTool = sessionPermission.exclude(["control"]);
export type PersonTool = z.infer<typeof personTool>;
/** The chosen tools in one fixed order without repeats; all of them is null, which means no limit. */
export function personTools(chosen: readonly PersonTool[] | null | undefined) {
  if (!chosen) return null;
  const kept = personTool.options.filter((tool) => chosen.includes(tool));
  return kept.length === personTool.options.length ? null : kept;
}

const generation = z.number().int().min(0).max(1024);
const options = z.strictObject({
  type: z.literal("permission-options"),
  generation,
  scopes: z.array(sessionPermission).max(8),
});
export const sessionPermissionSignal = z.discriminatedUnion("type", [
  options,
  z.strictObject({ type: z.literal("permission-hello"), generation }),
  z.strictObject({
    type: z.literal("permission-request"),
    generation,
    attempt: z.uuid(),
    scope: sessionPermission,
  }),
  z.strictObject({
    type: z.literal("permission-cancel"),
    generation,
    id: z.uuid(),
  }),
  z.strictObject({
    type: z.literal("permission-decision"),
    generation,
    id: z.uuid(),
    approved: z.boolean(),
  }),
]);
export type SessionPermissionSignal = z.infer<typeof sessionPermissionSignal>;

export const viewerPermissionSignal = z.discriminatedUnion("type", [
  options,
  z.strictObject({
    type: z.literal("permission-pending"),
    generation,
    attempt: z.uuid(),
    id: z.uuid(),
    scope: sessionPermission,
    timeoutMs: z.number().int().positive().max(30_000),
  }),
  z.strictObject({
    type: z.literal("permission-result"),
    generation,
    id: z.uuid(),
    outcome: z.enum(["approved", "denied", "cancelled", "expired"]),
  }),
  z.strictObject({
    type: z.literal("permission-unavailable"),
    generation,
    attempt: z.uuid(),
    scope: sessionPermission,
  }),
]);
export type ViewerPermissionSignal = z.infer<typeof viewerPermissionSignal>;
