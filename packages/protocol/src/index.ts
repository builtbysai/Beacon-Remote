import { z } from "zod";
export * from "./signin.js";
export * from "./session-permissions.js";
export * from "./drive-mapping.js";
export * from "./peer-identity.js";
export * from "./peer-wire.js";
export * from "./ui-tree.js";
export * from "./removal.js";
export * from "./device-link.js";
export * from "./terminal-finish.js";
export * from "./neighbour-look.js";

export const PROTOCOL_VERSION = 1;
// Separate signing domain and credential: a boot agent never receives a session grant.
export const bootBinding = z
  .object({
    version: z.literal(1),
    machineId: z.uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.uuid(),
    publicKey: z
      .string()
      .regex(/^[A-Za-z0-9+/]{43}=$/)
      .nullable(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();
export const bootHeartbeat = z
  .object({
    version: z.literal(1),
    machineId: z.uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.uuid(),
    // "asleep" and "off" are its last word before Windows goes.
    state: z.enum(["signed-out", "locked", "starting", "asleep", "off"]),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();
export function bootBindingMessage(
  machine: string,
  timestamp: number,
  nonce: string,
  key: string | null,
) {
  return `beacon-remote:boot-binding:v1\n${machine}\n${timestamp}\n${nonce}\n${key ?? "off"}`;
}
export function bootHeartbeatMessage(
  machine: string,
  timestamp: number,
  nonce: string,
  state: string,
) {
  return `beacon-remote:boot-heartbeat:v1\n${machine}\n${timestamp}\n${nonce}\n${state}`;
}
export const capability = z.enum(["desktop:view", "desktop:control"]);
// New codes are eight independent base32 symbols shown as XXXX-XXXX (40 bits; ADR 0068: one use, five minutes, a few tries
// from any one address). Codes issued before that were twelve symbols and stay valid until they expire. Grouping, case and
// spaces are presentation only; existing case-sensitive bearer invitations stay valid.
export const ENROLLMENT_CODE_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
export const enrollmentCode = z
  .string()
  .trim()
  .max(64)
  .transform((value) => {
    if (/^[A-Za-z0-9_-]{32,64}$/.test(value)) return value;
    const compact = value.replace(/[ -]/g, "").toUpperCase();
    if (/^[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{8}$/.test(compact))
      return `${compact.slice(0, 4)}-${compact.slice(4)}`;
    return /^[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{12}$/.test(compact)
      ? `${compact.slice(0, 4)}-${compact.slice(4, 8)}-${compact.slice(8)}`
      : value;
  })
  .pipe(
    z
      .string()
      .regex(
        /^(?:[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{4}-[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{4}(?:-[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{4})?|[A-Za-z0-9_-]{32,64})$/,
      ),
  );
export const enrollment = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    code: enrollmentCode,
    name: z.string().trim().min(1).max(80),
    publicKey: z.string().regex(/^[A-Za-z0-9+/]{43}=$/),
  })
  .strict();

/** Asks for every display in one picture, laid out as the computer arranges them, where one display's id would be. */
export const ALL_DISPLAYS = "all";
// A display the computer reports. The id is the Windows device name, or the name of the connector on Linux (HDMI-1).
export const displayInfo = z
  .object({
    id: z
      .string()
      .regex(/^(\\\\\.\\DISPLAY\d{1,3}|[A-Za-z0-9][A-Za-z0-9._-]{0,31})$/)
      .refine((id) => id !== ALL_DISPLAYS),
    width: z.number().int().min(1).max(32768),
    height: z.number().int().min(1).max(32768),
    primary: z.boolean(),
    // Where the computer places it, in the same pixels. A computer that reports this can show all displays at once.
    x: z.number().int().min(-131072).max(131072).optional(),
    y: z.number().int().min(-131072).max(131072).optional(),
  })
  .strict();
export type DisplayInfo = z.infer<typeof displayInfo>;
/** Whether a computer that reports these displays can show them all in one picture. */
export function canShowAllDisplays(
  displays: readonly Pick<DisplayInfo, "x" | "y">[],
): boolean {
  return (
    displays.length > 1 &&
    displays.every((entry) => entry.x !== undefined && entry.y !== undefined)
  );
}

const percent = z.number().int().min(0).max(100);
const bytes = z.number().int().min(0).max(Number.MAX_SAFE_INTEGER);
const celsius = z.number().int().min(1).max(150);
/** How a computer is doing (ADR 0101): numbers and drive letters, nothing about what is on it. */
export const machineHealth = z
  .object({
    /** Null until it has measured twice. */
    cpu: percent.nullable(),
    memory: z.object({ used: bytes, total: bytes }).strict(),
    /** Built-in and connected drives, not network drives or discs. */
    drives: z
      .array(
        z
          .object({
            name: z.string().regex(/^[A-Z]:$/),
            free: bytes,
            total: bytes,
          })
          .strict(),
      )
      .max(26),
    /** The graphics card's temperature, where it says so. Windows tells programs nothing reliable about the processor's. */
    graphics: celsius.nullable(),
    canSleep: z.boolean(),
  })
  .strict();
export type MachineHealth = z.infer<typeof machineHealth>;

/** What an owner can do to a computer without connecting to it (ADR 0102). */
export const POWER_ACTIONS = ["lock", "sleep", "signout"] as const;
export type PowerAction = (typeof POWER_ACTIONS)[number];

export const heartbeat = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    machineId: z.string().uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.string().uuid(),
    instanceId: z.uuid().optional(),
    // Canonical v3 binds the ordinary Windows host to its own process session.
    // Null is an explicit unavailable report; omission is the legacy domain.
    consoleSessionId: z
      .number()
      .int()
      .min(1)
      .max(0xfffffffe)
      .nullable()
      .optional(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
    displays: z.array(displayInfo).max(8).optional(),
    // How many people this computer can serve at once (ADR 0076); left out means one.
    viewers: z.number().int().min(1).max(8).optional(),
    // This computer keeps each person to the tools the owner chose (ADR 0077); left out means it cannot.
    personTools: z.boolean().optional(),
    // A phone or tablet; left out means a computer.
    phone: z.literal(true).optional(),
    // A Linux computer: it always asks there (ADR 0115).
    linux: z.literal(true).optional(),
    // This computer can end the owner's connection when it is not used; left out means it cannot.
    idleEnd: z.boolean().optional(),
    // It takes connections from its own network only (ADR 0109).
    homeOnly: z.boolean().optional(),
    // It can let a terminal finish its work after a disconnect (ADR 0080, item 9).
    terminalFinish: z.literal(true).optional(),
    // It can stay reachable while plugged in with the screen off (ADR 0127).
    stayReachable: z.literal(true).optional(),
    // Its user lets it look for the owner's other computers on its network when asked (ADR 0128).
    looks: z.literal(true).optional(),
    health: machineHealth.optional(),
    // For Wake-on-LAN (ADR 0042): hardware addresses, and a name for the local network the computer is on.
    network: z
      .object({
        macs: z
          .array(z.string().regex(/^[0-9A-F]{2}(:[0-9A-F]{2}){5}$/))
          .max(4),
        lan: z.string().regex(/^[0-9a-f]{16}$/),
      })
      .strict()
      .nullable()
      .optional(),
  })
  .strict()
  .refine(
    (body) =>
      body.consoleSessionId === undefined || body.instanceId !== undefined,
  );

// Exact canonical bytes signed by the native agent. No user-defined payload.
export function heartbeatMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
  instanceId?: string,
  consoleSessionId?: number | null,
): string {
  if (consoleSessionId !== undefined)
    return `beacon-remote:heartbeat:v3\n${machineId}\n${timestamp}\n${nonce}\n${instanceId ?? "off"}\n${consoleSessionId ?? "off"}`;
  if (instanceId)
    return `beacon-remote:heartbeat:v2\n${machineId}\n${timestamp}\n${nonce}\n${instanceId}`;
  return `beacon-remote:heartbeat:v1\n${machineId}\n${timestamp}\n${nonce}`;
}

// A computer raises or lowers its own access policy with the same key that signs presence.
// Only the computer can make itself reachable without a local Allow; the web app can only lower it.
export const accessPolicy = z.enum(["attended", "trusted"]);
export const accessRequest = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    machineId: z.string().uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.string().uuid(),
    mode: accessPolicy,
    allowControl: z.boolean(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict()
  .refine((request) => request.mode === "trusted" || !request.allowControl);

// Whether remembered helpers may connect without the local Allow, set only by the computer itself.
export const helpersLevel = z.enum(["off", "view", "control"]);
export const helpersRequest = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    machineId: z.string().uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.string().uuid(),
    level: helpersLevel,
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();

export function helpersMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
  level: z.infer<typeof helpersLevel>,
): string {
  return `beacon-remote:helpers:v1\n${machineId}\n${timestamp}\n${nonce}\n${level}`;
}

// The person at the computer asks for a one-time support code, signed with the computer's key.
export const supportRequest = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    machineId: z.string().uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.string().uuid(),
    capability,
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();

export function supportMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
  requested: z.infer<typeof capability>,
): string {
  return `beacon-remote:support:v1\n${machineId}\n${timestamp}\n${nonce}\n${requested}`;
}

// Support codes avoid look-alike characters; they are typed by a person from a voice or chat.
export const SUPPORT_CODE_ALPHABET = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
export const supportCode = z
  .string()
  .transform((value) => value.toUpperCase().replace(/[\s-]/g, ""))
  .pipe(z.string().regex(/^[ABCDEFGHJKMNPQRSTUVWXYZ23456789]{8}$/));

export function accessMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
  mode: "attended" | "trusted",
  allowControl: boolean,
): string {
  return `beacon-remote:access:v1\n${machineId}\n${timestamp}\n${nonce}\n${mode}\n${allowControl}`;
}

/** Activity an owner should look at: someone tried and was not let in. */
export const WARNING_ACTIONS: readonly string[] = [
  "account.signin.password-failed",
  "account.signin.code-failed",
  "desktop.view.denied",
  "desktop.control.denied",
];

export const IDLE_MINUTES = [5, 15, 30, 60] as const;
export type IdleMinutes = (typeof IDLE_MINUTES)[number];

export interface Machine {
  id: string;
  name: string;
  // The owner's own label for organising many computers; null when unset.
  group: string | null;
  online: boolean;
  bootState?: "signed-out" | "locked" | "starting" | "asleep" | "off" | null;
  hostInstanceId?: string | null;
  hostConsoleSessionId?: number | null;
  // The computer's identity key (URL-safe base64 of its 32-byte Ed25519 public key), for pinning (ADR 0061).
  identityKey?: string;
  lastSeenAt: string | null;
  revokedAt: string | null;
  // The computer's own access policy (ADR 0021). Only the computer can raise it.
  accessMode: "attended" | "trusted";
  allowControl: boolean;
  helpersUnattended: "off" | "view" | "control";
  displays: DisplayInfo[];
  /** Minutes without use after which the owner's connection ends; null keeps it open. */
  idleMinutes?: IdleMinutes | null;
  /** Whether the computer can do that. */
  canEndIdle?: boolean;
  /** It takes connections from its own network only; it can be changed only there (ADR 0109). */
  homeOnly?: boolean;
  /** A terminal may finish its work after a disconnect (ADR 0080, item 9), and whether the computer can. */
  terminalFinish?: boolean;
  canTerminalFinish?: boolean;
  /** Until when a terminal runs alone there now, in milliseconds since 1970; null when none does. */
  terminalFinishingUntil?: number | null;
  /** It stays awake while plugged in (ADR 0127), and whether the computer can. */
  stayReachable?: boolean;
  canStayReachable?: boolean;
  /** Gone, and another of the owner's computers on its network may be asked whether it still answers there (ADR 0128). */
  canLook?: boolean;
  linux?: boolean;
  // A computer made by a one-use support link (ADR 0038); it lives in the support queue, not the everyday list.
  temporary?: boolean;
  // The owner asked to uninstall this computer (ADR 0039): pending until it confirms, then uninstalledAt is set.
  // Offline, but another of the owner's computers on the same network can send it a wake signal (ADR 0042).
  /** The owner's own labels, note and star; shown to the owner only. */
  tags?: string[];
  note?: string | null;
  favourite?: boolean;
  canWake?: boolean;
  /** Whether that would work once it is asleep. */
  wakeable?: boolean;
  /** Its last report, for its owner only; null from an app that does not send one. */
  health?: MachineHealth | null;
  /** The drives in it that are nearly full. */
  lowDrives?: string[];
  /** An Android phone or tablet. */
  phone?: boolean;
  uninstallPending?: boolean;
  removalStage?: "unknown" | "incomplete" | "finalizing" | "verified" | null;
  uninstalledAt?: string | null;
}

// Later WebRTC: reliable ordered state/keys/buttons; unreliable unordered pointer
// movement only. Every frame includes session + lease identity and sequence.
export const inputEnvelope = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    sessionId: z.string().uuid(),
    leaseId: z.string().uuid(),
    sequence: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER),
    input: z.discriminatedUnion("type", [
      z
        .object({
          type: z.literal("move_pointer"),
          displayId: z.string().min(1).max(80),
          x: z.number().int().nonnegative(),
          y: z.number().int().nonnegative(),
        })
        .strict(),
      z
        .object({
          type: z.literal("button"),
          button: z.enum(["left", "right", "middle"]),
          down: z.boolean(),
        })
        .strict(),
      z
        .object({
          type: z.literal("scroll"),
          horizontal: z.number().int().min(-32767).max(32767),
          vertical: z.number().int().min(-32767).max(32767),
        })
        .strict(),
      // A phone's system keys. Only a viewer of an Android phone sends this.
      z
        .object({
          type: z.literal("nav"),
          action: z.enum(["back", "home", "recents", "notifications"]),
        })
        .strict(),
      // A locked pointer's movement, for a computer that offers it (sign-in display `relativeMouse`).
      z
        .object({
          type: z.literal("move_relative"),
          dx: z.number().int().min(-4096).max(4096),
          dy: z.number().int().min(-4096).max(4096),
        })
        .strict(),
      // A pen, for a computer that offers it (sign-in display `pen`).
      z
        .object({
          type: z.literal("pen"),
          displayId: z.string().min(1).max(80),
          x: z.number().int().nonnegative(),
          y: z.number().int().nonnegative(),
          phase: z.enum(["hover", "down", "move", "up", "leave"]),
          pressure: z.number().int().min(0).max(1024),
          tiltX: z.number().int().min(-90).max(90),
          tiltY: z.number().int().min(-90).max(90),
          barrel: z.boolean(),
          eraser: z.boolean(),
        })
        .strict(),
      // Real touch: every finger on the viewer, for a computer that offers it (sign-in display `touch`).
      z
        .object({
          type: z.literal("touch"),
          displayId: z.string().min(1).max(80),
          contacts: z
            .array(
              z
                .object({
                  id: z.number().int().min(0).max(9),
                  x: z.number().int().nonnegative(),
                  y: z.number().int().nonnegative(),
                  phase: z.enum(["down", "move", "up"]),
                })
                .strict(),
            )
            .min(1)
            .max(10),
        })
        .strict(),
      z.object({ type: z.literal("release_all") }).strict(),
      z.object({ type: z.literal("keep_alive") }).strict(),
      z.object({ type: z.literal("clipboard_read") }).strict(),
      z
        .object({
          type: z.literal("type_text"),
          text: z
            .string()
            .min(1)
            .max(256)
            .refine((text) =>
              Array.from(text).every((character) => {
                const code = character.charCodeAt(0);
                return code >= 32 && (code < 127 || code > 159);
              }),
            ),
        })
        .strict(),
      z
        .object({
          type: z.literal("key"),
          scanCode: z.number().int().min(1).max(127),
          extended: z.boolean(),
          down: z.boolean(),
        })
        .strict(),
    ]),
  })
  .strict();

// Temporary support (ADR 0038). The technician's link carries a short-lived, single-use token; the support client
// redeems it once and becomes a temporary computer in the technician's waiting list.
export const SUPPORT_LINK_TOKEN = /^[A-Za-z0-9_-]{32}$/;
export const supportClaim = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    token: z.string().regex(SUPPORT_LINK_TOKEN),
    name: z.string().trim().min(1).max(80),
    publicKey: z.string().regex(/^[A-Za-z0-9+/]{43}=$/),
  })
  .strict();

// The support client tells the server the person ended support, signed with its temporary identity key.
export const supportEndRequest = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    machineId: z.string().uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.string().uuid(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();

export function supportEndMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
): string {
  return `beacon-remote:support-end:v1\n${machineId}\n${timestamp}\n${nonce}`;
}

// The computer confirms it removed itself after the owner asked (ADR 0039); same shape as the support-end request.
export const removalReceipt = supportEndRequest.extend({
  version: z.literal(2),
  requestedAt: z.number().int().positive(),
  stage: z.enum(["incomplete", "finalizing", "verified"]),
});

export function receiptMessage(
  r: Omit<z.infer<typeof removalReceipt>, "signature">,
) {
  return [
    "beacon-remote:uninstall:v2",
    r.machineId,
    r.requestedAt,
    r.stage,
    r.timestamp,
    r.nonce,
  ].join("\n");
}

export function uninstallMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
): string {
  return `beacon-remote:uninstall:v1\n${machineId}\n${timestamp}\n${nonce}`;
}

// Chat from the person being helped (ADR 0040): one signed request sends an optional message and fetches new ones.
export const chatRequest = z
  .object({
    version: z.literal(PROTOCOL_VERSION),
    machineId: z.string().uuid(),
    timestamp: z.number().int().positive(),
    nonce: z.string().uuid(),
    since: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER),
    text: z.string().trim().min(1).max(1000).optional(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();

export function chatMessage(
  machineId: string,
  timestamp: number,
  nonce: string,
  since: number,
  textSha256: string,
): string {
  return `beacon-remote:chat:v1\n${machineId}\n${timestamp}\n${nonce}\n${since}\n${textSha256}`;
}
