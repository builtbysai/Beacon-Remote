import { z } from "zod";
import { hostProofWire, viewerKeyWire } from "./peer-wire.js";
import { viewerPermissionSignal } from "./session-permissions.js";

export const signinAttentionInput = z.discriminatedUnion("type", [
  z.object({ type: z.literal("secure_attention") }).strict(),
  // The person answered "Still there?" (sent only after the computer's `idle` message).
  z.object({ type: z.literal("still_here") }).strict(),
  // ADR 0068: privacy mode on the owner's desktop (the local monitor blanked while the viewer works).
  z.object({ type: z.literal("local_privacy"), blank: z.boolean() }).strict(),
  // Show another of the owner's monitors (0 is the main one).
  z
    .object({
      type: z.literal("select_monitor"),
      index: z.number().int().min(0).max(15),
    })
    .strict(),
  // Show every monitor at once, laid out as Windows arranges them (only when the display message has `canShowAll`).
  z.object({ type: z.literal("all_monitors") }).strict(),
  // The viewer draws the pointer at its own mouse position (no round trip); the computer sends the shape instead.
  z.object({ type: z.literal("local_cursor"), on: z.boolean() }).strict(),
  // Roadmap M7: the owner's application windows (the computer answers `windows`), and showing one of them (only when
  // the display message has `appWindows`).
  z.object({ type: z.literal("list_windows") }).strict(),
  // ADR 0071: also send each small frame on the `beacon-frames-v1` channel (only when the display message has
  // `fastFrames`).
  z.object({ type: z.literal("fast_frames") }).strict(),
  // Roadmap M5: the computer's sound on or off (only when the display message has `sound`).
  z.object({ type: z.literal("sound"), on: z.boolean() }).strict(),
  // Roadmap M6: the viewer's camera on or off (only when the display message has `camera`, ADR 0073).
  z.object({ type: z.literal("camera"), on: z.boolean() }).strict(),
  // ADR 0080: a terminal on or off, and whether this page shows the picture (only when the display message has
  // `terminal`).
  z.object({ type: z.literal("terminal"), on: z.boolean() }).strict(),
  // ADR 0082: tunnels to ports on or off (only when the display message has `ports`).
  z.object({ type: z.literal("ports"), on: z.boolean() }).strict(),
  // ADR 0118: a check for what is wrong, on or off (only when the display message has `check`).
  z.object({ type: z.literal("check"), on: z.boolean() }).strict(),
  z.object({ type: z.literal("picture"), on: z.boolean() }).strict(),
  // ADR 0110: less data for the picture, or as much as it needs (only when the display message has `lessData`).
  z.object({ type: z.literal("less_data"), on: z.boolean() }).strict(),
  // ADR 0125: the space this page has for the picture, in screen pixels (only when the display message has
  // `pictureSpace`).
  z
    .object({
      type: z.literal("picture_space"),
      width: z.number().int().min(1).max(16_384),
      height: z.number().int().min(1).max(16_384),
    })
    .strict(),
  // Roadmap M4: share a folder of this device as a drive on the computer (only when the display message has
  // `shareFolder`).
  z.object({ type: z.literal("share_folder"), on: z.boolean() }).strict(),
  z
    .object({
      type: z.literal("select_window"),
      id: z.number().int().min(1).max(Number.MAX_SAFE_INTEGER),
    })
    .strict(),
  // ADR 0071: times this input channel; the computer answers `latency_pong` with the same id (only when the display
  // message has `latencyPing`).
  z
    .object({
      type: z.literal("latency_ping"),
      id: z
        .number()
        .int()
        .min(1)
        .max(2 ** 31),
    })
    .strict(),
]);

// Deliberately distinct from boot presence and ordinary desktop authorization.
const signed = {
  version: z.literal(1),
  machineId: z.uuid(),
  timestamp: z.number().int().positive(),
  nonce: z.uuid(),
  signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
} as const;
// Lower-only service action, independent of worker/console availability.
export const signinDisableProof = z.object(signed).strict();
export function signinDisableMessage(
  b: z.infer<typeof signinDisableProof>,
): string {
  return `beacon-remote:signin-disable:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}`;
}
// ADR 0078: the service says which browsers its computer lets in, and asks for approvals and removals.
export const signinViewersProof = z
  .object({
    ...signed,
    approved: z.array(viewerKeyWire).max(32),
    people: z.array(viewerKeyWire).max(32).optional(),
  })
  .strict();
export function signinViewersMessage(
  b: z.infer<typeof signinViewersProof>,
): string {
  // A computer from before ADR 0097 says nothing about people.
  const body = `${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.approved.join(",")}`;
  return b.people
    ? `beacon-remote:signin-viewers:v2\n${body}\n${b.people.join(",")}`
    : `beacon-remote:signin-viewers:v1\n${body}`;
}
// The signed-in host asks which browsers could be approved on the computer itself; signed with the machine key.
export const hostViewersProof = z.object(signed).strict();
export function hostViewersMessage(
  b: z.infer<typeof hostViewersProof>,
): string {
  return `beacon-remote:host-viewers:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}`;
}
export const signinBinding = z
  .object({
    ...signed,
    publicKey: z
      .string()
      .regex(/^[A-Za-z0-9+/]{43}=$/)
      .nullable(),
  })
  .strict();
export const signinHeartbeat = z
  .object({
    ...signed,
    instanceId: z.uuid(),
    consoleSessionId: z.number().int().min(1).max(0xfffffffe),
    // "owner-desktop" (ADR 0068): the same ready worker continues on a console its owner has signed in to.
    // "other-user": the console is signed in by someone other than the owner (never with a worker).
    state: z.enum([
      "unavailable",
      "sign-in",
      "signed-in",
      "owner-desktop",
      "other-user",
    ]),
    // The native endpoint must establish its worker/desktop boundary before reporting ready.
    workerReady: z.boolean(),
    // Present only in canonical domain v2. The private key remains in the
    // scoped worker; legacy presence has no worker transport credential.
    workerPublicKey: z
      .string()
      .regex(/^[A-Za-z0-9+/]{43}=$/)
      .nullable()
      .optional(),
  })
  .strict()
  // A worker (ready, with its key) exists only on the sign-in screen or, continuing, on its owner's desktop.
  .refine(
    (b) =>
      !b.workerReady || b.state === "sign-in" || b.state === "owner-desktop",
  )
  .refine(
    (b) =>
      b.state === "sign-in" ||
      b.state === "owner-desktop" ||
      b.workerPublicKey == null,
  )
  .refine((b) => b.state !== "owner-desktop" || b.workerReady)
  .refine((b) => !b.workerReady || b.workerPublicKey !== null);
export function signinBindingMessage(b: z.infer<typeof signinBinding>): string {
  return `beacon-remote:signin-binding:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.publicKey ?? "off"}`;
}
export function signinHeartbeatMessage(
  b: z.infer<typeof signinHeartbeat>,
): string {
  const domain = b.workerPublicKey === undefined ? "v1" : "v2";
  return `beacon-remote:signin-heartbeat:${domain}\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.instanceId}\n${b.consoleSessionId}\n${b.state}\n${b.workerReady ? "ready" : "unavailable"}${b.workerPublicKey === undefined ? "" : `\n${b.workerPublicKey ?? "off"}`}`;
}

export const signinLeaseProof = z
  .object({
    ...signed,
    leaseId: z.uuid(),
    instanceId: z.uuid(),
    consoleSessionId: z.number().int().min(1).max(0xfffffffe),
  })
  .strict();
export const signinPendingProof = z
  .object({
    ...signed,
    instanceId: z.uuid(),
    consoleSessionId: z.number().int().min(1).max(0xfffffffe),
  })
  .strict();
export function signinPendingProofMessage(
  b: z.infer<typeof signinPendingProof>,
): string {
  return `beacon-remote:signin-pending:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.instanceId}\n${b.consoleSessionId}`;
}
// A locked console showing the lock-screen picture asks whether a viewer wants the
// password prompt raised. The answer is a yes/no only; it carries no lease or grant.
export const signinWakeProof = z
  .object({
    ...signed,
    consoleSessionId: z.number().int().min(1).max(0xfffffffe),
    // How long the server may hold the answer waiting for a viewer's request (a long poll), so a Connect reaches the
    // computer at once instead of on its next poll. Not signed: it changes only when the answer comes, never what
    // it says. Absent (older computers): answered at once.
    waitMillis: z.number().int().min(0).max(20_000).optional(),
  })
  .strict();
export function signinWakeProofMessage(
  b: z.infer<typeof signinWakeProof>,
): string {
  return `beacon-remote:signin-wake:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.consoleSessionId}`;
}
/** One line, so that it cannot stand for the next one in what is signed. */
const line = z
  .string()
  .max(120)
  .regex(/^[^\r\n]*$/);
// The sign-in service says that a Windows prompt waits on the owner's desktop, or that none does (ADR 0103). What
// Windows says about the program goes along; no picture, no path and no answer.
export const signinPromptProof = z
  .object({
    ...signed,
    prompt: z
      .strictObject({
        id: z.uuid(),
        program: line,
        publisher: line,
      })
      .nullable(),
  })
  .strict();
/** An ordinary program's question is told in the same shape by the owner's own app, under its own key and purpose. */
export function signinPromptMessage(
  b: z.infer<typeof signinPromptProof>,
  purpose: "signin-prompt" | "program-question" = "signin-prompt",
): string {
  return `beacon-remote:${purpose}:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${
    b.prompt
      ? `${b.prompt.id}\n${b.prompt.program}\n${b.prompt.publisher}`
      : "none"
  }`;
}
export function signinLeaseProofMessage(
  b: z.infer<typeof signinLeaseProof>,
): string {
  return `beacon-remote:signin-lease:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.leaseId}\n${b.instanceId}\n${b.consoleSessionId}`;
}

// Same bounded identity fields, deliberately distinct signature purpose/key.
export const signinWorkerConnectProof = signinLeaseProof;
export function signinWorkerConnectMessage(
  b: z.infer<typeof signinWorkerConnectProof>,
): string {
  return `beacon-remote:signin-worker-connect:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.leaseId}\n${b.instanceId}\n${b.consoleSessionId}`;
}
export const signinHandoffProof = signinLeaseProof;
export function signinHandoffMessage(
  b: z.infer<typeof signinHandoffProof>,
): string {
  return `beacon-remote:signin-handoff:v1\n${b.machineId}\n${b.timestamp}\n${b.nonce}\n${b.leaseId}\n${b.instanceId}\n${b.consoleSessionId}`;
}
export const signinHandoffStatus = z.discriminatedUnion("state", [
  z.object({ state: z.literal("pending") }).strict(),
  z
    .object({
      state: z.literal("ready"),
      machineId: z.uuid(),
      leaseId: z.uuid(),
      instanceId: z.uuid(),
      consoleSessionId: z.number().int().min(1).max(0xfffffffe),
      hostContext: z
        .object({
          instanceId: z.uuid(),
          consoleSessionId: z.number().int().min(1).max(0xfffffffe),
        })
        .strict(),
    })
    .strict(),
]);

// Browser-visible reservations are separate from ordinary desktop grants.
// Neither metadata nor a reservation establishes a live native media peer.
export const signinLeaseRenewal = z
  .object({
    scope: z.literal("windows:sign-in"),
    expiresAtMillis: z.number().int().positive().max(Number.MAX_SAFE_INTEGER),
  })
  .strict();
export const signinLeaseReservation = signinLeaseRenewal
  .extend({
    id: z.uuid(),
    connectable: z.boolean(),
    files: z.literal(false),
    clipboard: z.literal(false),
    audio: z.literal(false),
    recording: z.literal(false),
    automation: z.literal(false),
  })
  .strict();
export type SignInLeaseReservation = z.infer<typeof signinLeaseReservation>;

const signinContext = {
  scope: z.literal("windows:sign-in"),
  leaseId: z.uuid(),
  instanceId: z.uuid(),
  consoleSessionId: z.number().int().min(1).max(0xfffffffe),
} as const;
export const signinScopeContext = z.object(signinContext).strict();
export const signinAttentionResult = z
  .object({
    ...signinContext,
    type: z.literal("secure-attention"),
    version: z.literal(1),
    sequence: z.number().int().min(1).max(Number.MAX_SAFE_INTEGER),
    status: z.enum(["requested", "policy-unavailable", "unavailable"]),
  })
  .strict();
/**
 * How the computer's own key vouched for its sign-in service's key when sign-in access was set up: the service's key and
 * the signature over `signinBindingMessage`. The viewer checks it against the key it remembers for the computer.
 */
export const signinEndpointBinding = z
  .object({
    publicKey: z.string().regex(/^[A-Za-z0-9+/]{43}=$/),
    timestamp: z.number().int().positive(),
    nonce: z.uuid(),
    signature: z.string().regex(/^[A-Za-z0-9+/]{86}==$/),
  })
  .strict();
export type SignInEndpointBinding = z.infer<typeof signinEndpointBinding>;
export const signinSignalReady = z
  .object({
    type: z.literal("ready"),
    ...signinContext,
    workerPublicKey: z.string().regex(/^[A-Za-z0-9+/]{43}=$/),
    binding: signinEndpointBinding.optional(),
    iceServers: z
      .array(
        z
          .object({
            urls: z
              .array(
                z
                  .string()
                  .min(1)
                  .max(256)
                  .regex(/^(stun|turn|turns):[^\s/@#]+$/),
              )
              .min(1)
              .max(3),
            username: z.string().min(1).max(256).optional(),
            credential: z.string().min(1).max(256).optional(),
          })
          .strict(),
      )
      // A server without a relay names none.
      .max(2),
    iceTransportPolicy: z.enum(["all", "relay"]),
    files: z.literal(false),
    clipboard: z.literal(false),
    audio: z.literal(false),
    recording: z.literal(false),
    automation: z.literal(false),
  })
  .strict();
// A handoff still receives an ordinary grant under freshly checked policy.
export const signinDesktopGrant = z
  .object({
    id: z.uuid(),
    source: z.literal("desktop"),
    capability: z.literal("desktop:control"),
    approval: z.literal("policy"),
    expiresAtMillis: z.number().int().nonnegative(),
    reconnectSeconds: z.number().int().min(0).max(86400).optional(),
    iceServers: z
      .array(
        z
          .object({
            urls: z
              .array(
                z
                  .string()
                  .max(2048)
                  .regex(/^(stun|turn|turns):\S+$/),
              )
              .min(1)
              .max(8),
            username: z.string().max(1024).optional(),
            credential: z.string().max(1024).optional(),
          })
          .strict(),
      )
      .max(8),
    iceTransportPolicy: z.enum(["all", "relay"]),
  })
  .strict();
export const signinSignalCandidate = z
  .object({
    type: z.literal("candidate"),
    candidate: z.string().max(2048),
    sdpMid: z.string().max(32).nullable().optional(),
    sdpMLineIndex: z.number().int().min(0).max(16).nullable().optional(),
  })
  .strict();
export const signinViewerSignal = z.discriminatedUnion("type", [
  signinSignalReady,
  z
    .object({
      type: z.literal("peer-ready"),
      scope: z.literal("windows:sign-in"),
    })
    .strict(),
  z
    .object({
      type: z.literal("offer"),
      sdp: z.string().min(1).max(32768),
      peer: hostProofWire.optional(),
    })
    .strict(),
  signinSignalCandidate,
  // ADR 0068 stage 2: live permission requests for the tools a continuing console connection carries.
  ...viewerPermissionSignal.options,
]);
export const signinDisplay = z
  .object({
    type: z.literal("display"),
    version: z.literal(1),
    ...signinContext,
    // What is shown now. The number changes with it, and pointer input names it back (ADR 0087).
    id: z.string().regex(/^signin-primary(-\d{1,9})?$/),
    width: z.number().int().min(1).max(32768),
    height: z.number().int().min(1).max(32768),
    // Full HD on the sign-in screen; the owner's desktop may be encoded at its own resolution, up to 4K.
    encodedWidth: z
      .number()
      .int()
      .min(2)
      .max(3840)
      .refine((v) => v % 2 === 0),
    encodedHeight: z
      .number()
      .int()
      .min(2)
      .max(2160)
      .refine((v) => v % 2 === 0),
    cursorComposited: z.literal(true),
    // The computer can leave the pointer out of the picture and send its shape (`local_cursor`).
    // False while every monitor is shown at once: the pointer is then in the picture.
    localCursor: z.boolean().optional(),
    // ADR 0068, several monitors on the owner's desktop: how many there are and which one is shown. A worker that
    // sends these may send the message again after the viewer picks another monitor. While every monitor is shown at
    // once, `monitor` is the count (one past the last) and `allMonitors` is true.
    monitors: z.number().int().min(1).max(16).optional(),
    monitor: z.number().int().min(0).max(16).optional(),
    allMonitors: z.boolean().optional(),
    // Where each monitor is, in the order `select_monitor` counts them (the main one first), in physical pixels.
    screens: z
      .array(
        z
          .object({
            x: z.number().int().min(-65536).max(65536),
            y: z.number().int().min(-65536).max(65536),
            width: z.number().int().min(1).max(32768),
            height: z.number().int().min(1).max(32768),
          })
          .strict(),
      )
      .max(16)
      .optional(),
    // This computer understands `all_monitors` (older ones end the connection on a message they do not know).
    canShowAll: z.literal(true).optional(),
    // This computer takes real touch (`touch` input with every finger), not only the mouse (roadmap M3).
    touch: z.literal(true).optional(),
    // This computer takes a pen (`pen` input with pressure, tilt, barrel and eraser).
    pen: z.literal(true).optional(),
    // This computer shows one application window on request (`list_windows`, `select_window`), and which one now.
    appWindows: z.literal(true).optional(),
    // This computer sends its sound on request (`sound`), on the `beacon-sound-v1` channel.
    sound: z.literal(true).optional(),
    // This computer opens a terminal on request (`terminal`), on the `beacon-terminal-v1` channel (ADR 0080).
    terminal: z.literal(true).optional(),
    // This computer carries tunnels to ports on request (`ports`), on the `beacon-ports-v1` channel (ADR 0082).
    ports: z.literal(true).optional(),
    // This computer looks for what is wrong on request (`check`), on the `beacon-check-v1` channel (ADR 0118).
    check: z.literal(true).optional(),
    // This computer holds the picture to less data on request (`less_data`, ADR 0110).
    lessData: z.literal(true).optional(),
    // This computer makes the picture no larger than the viewer can show it (`picture_space`, ADR 0125).
    pictureSpace: z.literal(true).optional(),
    // This computer shows a folder the viewer shares as a drive (`share_folder`, ADR 0072).
    shareFolder: z.literal(true).optional(),
    // This computer can show the viewer's camera as its own (`camera`), on the `beacon-camera-v1` channel (ADR 0073).
    camera: z.literal(true).optional(),
    // The shared folder can be read-write: the viewer's share message may allow changes (ADR 0072).
    shareFolderWrite: z.literal(true).optional(),
    appWindow: z
      .number()
      .int()
      .min(1)
      .max(Number.MAX_SAFE_INTEGER)
      .nullable()
      .optional(),
    // This computer takes relative mouse moves (`move_relative`, a locked pointer).
    relativeMouse: z.literal(true).optional(),
    // This computer answers `latency_ping` (ADR 0071).
    latencyPing: z.literal(true).optional(),
    // This computer also sends small frames on a channel of their own on request (`fast_frames`, ADR 0071).
    fastFrames: z.literal(true).optional(),
  })
  .strict();
// The owner's application windows, answering `list_windows` (titles only, at most 40).
export const signinWindows = z
  .object({
    type: z.literal("windows"),
    version: z.literal(1),
    scope: z.literal("windows:sign-in"),
    leaseId: z.string().uuid(),
    instanceId: z.string().uuid(),
    consoleSessionId: z.number().int().min(1).max(0xfffffffe),
    windows: z
      .array(
        z
          .object({
            id: z.number().int().min(1).max(Number.MAX_SAFE_INTEGER),
            title: z.string().min(1).max(200),
          })
          .strict(),
      )
      .max(40),
  })
  .strict();
// Why the computer is ending this connection, sent just before it does (so the viewer explains instead of waiting).
export const signinEnded = z
  .object({
    type: z.literal("ended"),
    version: z.literal(1),
    ...signinContext,
    reason: z.enum(["another-user", "idle", "stopped"]),
  })
  .strict();
// Nobody has used this connection for a while: it ends in this many seconds. 0 takes the warning back.
export const signinIdle = z
  .object({
    type: z.literal("idle"),
    version: z.literal(1),
    ...signinContext,
    seconds: z.number().int().min(0).max(60),
  })
  .strict();
// The pointer for a viewer that draws it itself: its image and hotspot whenever it changes, or null to hide the
// viewer's own pointer (hidden on the computer, or too large and left in the picture). A PNG at most 128x128, small enough for one message.
export const signinCursor = z
  .object({
    type: z.literal("cursor"),
    version: z.literal(1),
    ...signinContext,
    shape: z
      .object({
        width: z.number().int().min(1).max(128),
        height: z.number().int().min(1).max(128),
        hotX: z.number().int().min(0).max(127),
        hotY: z.number().int().min(0).max(127),
        png: z.base64().max(3600),
      })
      .strict()
      .nullable(),
  })
  .strict();
export type SignInReady = z.infer<typeof signinSignalReady>;
export type SignInContext = Pick<
  SignInReady,
  "leaseId" | "instanceId" | "consoleSessionId"
>;
/**
 * ADR 0120: where the owner is on a computer, so that another of their devices opens the same. Only the name of a tool
 * and of a display: nothing typed, copied, opened or shown.
 */
export const viewerPlace = z
  .object({
    tool: z.enum(["picture", "picture-files", "files", "terminal", "check"]),
    display: z
      .union([z.literal("all"), z.number().int().min(0).max(63)])
      .optional(),
  })
  .strict();
export type ViewerPlace = z.infer<typeof viewerPlace>;

export const signinAuthorityState = z
  .object({
    enabled: z.boolean(),
    // "other-user": someone other than the owner is signed in, so there is nothing to connect to now.
    state: z.enum(["unavailable", "sign-in", "signed-in", "other-user"]),
    endpointReady: z.boolean(),
    connectable: z.boolean(),
    // Locked, showing the lock-screen picture: a viewer may ask for the password prompt.
    wakeable: z.boolean().optional(),
    // ADR 0068: one connection from the lock screen to the desktop (no handoff to a second connection).
    continuity: z.boolean().optional(),
    // ADR 0097: for a person the owner allowed; they wait while the owner is connected.
    ownerFirst: z.boolean().optional(),
    // ADR 0120: open on another device of the same account, or just gone on there.
    elsewhere: z.object({ place: viewerPlace.optional() }).strict().optional(),
  })
  .strict();
