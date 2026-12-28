import { logEvent } from "./event-log.js";

export class ApiError extends Error {
  constructor(public readonly status: number) {
    super(
      status === 401
        ? "Please sign in."
        : status === 429
          ? "Too many requests. Wait a moment and try again."
          : status === 422
            ? "That password has appeared in a data leak. Choose another one."
            : "Request failed. Please try again.",
    );
    this.name = "ApiError";
  }
}

export async function api<T>(
  path: string,
  body?: unknown,
  signal?: AbortSignal,
): Promise<T> {
  const response = await fetch(`/api/${path}`, {
    method: body === undefined ? "GET" : "POST",
    credentials: "same-origin",
    headers: {
      // So an email can give a time the way this person reads it.
      "X-Time-Zone": Intl.DateTimeFormat().resolvedOptions().timeZone ?? "",
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
  });
  // Its name without ids; reading a list that worked every few seconds says nothing.
  if (body !== undefined || !response.ok)
    logEvent(
      "request",
      `${path.replace(/[?].*$/, "").replace(/[0-9a-f-]{36}/g, "id")} ${response.status}`,
    );
  if (!response.ok) throw new ApiError(response.status);
  return response.json() as Promise<T>;
}
