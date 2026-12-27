import {
  inputEnvelope,
  signinDisplay,
  signinScopeContext,
  signinAttentionInput,
  signinAttentionResult,
  signinCursor,
  signinEnded,
  signinIdle,
  signinWindows,
  type SignInContext,
} from "@beacon-remote/protocol";

export type SignInInputScope = SignInContext & {
  live: () => boolean;
  /** The network is away for a moment: input is dropped, never kept for later. Absent: no. */
  away?: () => boolean;
  /** Whether Windows takes a finger as touch on what is shown now; otherwise a tap is a click. Absent: yes. */
  fingersAsTouch?: () => boolean;
  attentionState?: (pending: boolean) => void;
};
export function signInAttentionReply(
  raw: string,
  scope: SignInContext,
  sequence: number,
) {
  try {
    if (new TextEncoder().encode(raw).length > 4096) return null;
    const parsed = signinAttentionResult.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    const reply = parsed.data;
    return reply.leaseId === scope.leaseId &&
      reply.instanceId === scope.instanceId &&
      reply.consoleSessionId === scope.consoleSessionId &&
      reply.sequence === sequence
      ? reply
      : null;
  } catch {
    return null;
  }
}
export function signInDisplay(raw: string, scope: SignInContext) {
  try {
    if (new TextEncoder().encode(raw).length > 4096) return null;
    const parsed = signinDisplay.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    const display = parsed.data;
    if (
      display.leaseId !== scope.leaseId ||
      display.instanceId !== scope.instanceId ||
      display.consoleSessionId !== scope.consoleSessionId
    )
      return null;
    return display;
  } catch {
    return null;
  }
}
/** Why the computer is ending this connection, or null when the message is not one for this scope. */
/** The computer's list of the owner's application windows, for this lease only. */
export function signInWindows(raw: string, scope: SignInContext) {
  try {
    if (raw.length > 32_768 || !raw.includes('"type":"windows"')) return null;
    const parsed = signinWindows.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    return parsed.data.leaseId === scope.leaseId &&
      parsed.data.instanceId === scope.instanceId &&
      parsed.data.consoleSessionId === scope.consoleSessionId
      ? parsed.data.windows
      : null;
  } catch {
    return null;
  }
}

export function signInEnded(raw: string, scope: SignInContext) {
  try {
    if (raw.length > 1024 || !raw.includes('"type":"ended"')) return null;
    const parsed = signinEnded.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    return parsed.data.leaseId === scope.leaseId &&
      parsed.data.instanceId === scope.instanceId &&
      parsed.data.consoleSessionId === scope.consoleSessionId
      ? parsed.data.reason
      : null;
  } catch {
    return null;
  }
}
/** In how many seconds the computer ends this unused connection (0: no longer), or null when it is not for this scope. */
export function signInIdle(raw: string, scope: SignInContext) {
  try {
    if (raw.length > 1024 || !raw.includes('"type":"idle"')) return null;
    const parsed = signinIdle.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    return parsed.data.leaseId === scope.leaseId &&
      parsed.data.instanceId === scope.instanceId &&
      parsed.data.consoleSessionId === scope.consoleSessionId
      ? parsed.data.seconds
      : null;
  } catch {
    return null;
  }
}
/** The computer's pointer for this viewer to draw itself, or null when the message is not one for this scope. */
export function signInCursor(raw: string, scope: SignInContext) {
  try {
    if (raw.length > 120_000 || !raw.includes('"type":"cursor"')) return null;
    const parsed = signinCursor.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    const cursor = parsed.data;
    if (
      cursor.leaseId !== scope.leaseId ||
      cursor.instanceId !== scope.instanceId ||
      cursor.consoleSessionId !== scope.consoleSessionId ||
      (cursor.shape &&
        (cursor.shape.hotX >= cursor.shape.width ||
          cursor.shape.hotY >= cursor.shape.height))
    )
      return null;
    return cursor;
  } catch {
    return null;
  }
}
export function signInInput(
  scope: SignInInputScope,
  sequence: number,
  input: Record<string, unknown>,
): string {
  if (!scope.live()) throw new Error("Sign-in input ended");
  if (
    sequence < 1 ||
    !signinScopeContext.safeParse({
      scope: "windows:sign-in",
      leaseId: scope.leaseId,
      instanceId: scope.instanceId,
      consoleSessionId: scope.consoleSessionId,
    }).success
  )
    throw new Error("Invalid sign-in input context");
  const parsed = inputEnvelope.safeParse({
    version: 1,
    sessionId: scope.leaseId,
    leaseId: scope.leaseId,
    sequence,
    input,
  });
  const attention = signinAttentionInput.safeParse(input);
  const event = parsed.success
    ? parsed.data.input
    : attention.success
      ? attention.data
      : null;
  if (
    !event ||
    !Number.isSafeInteger(sequence) ||
    event.type === "clipboard_read" ||
    event.type === "nav"
  )
    throw new Error("Unsupported sign-in input");
  const body = JSON.stringify({
    version: 1,
    scope: "windows:sign-in",
    leaseId: scope.leaseId,
    instanceId: scope.instanceId,
    consoleSessionId: scope.consoleSessionId,
    sequence,
    input: event,
  });
  if (new TextEncoder().encode(body).length > 4096)
    throw new Error("Sign-in input too large");
  return body;
}
