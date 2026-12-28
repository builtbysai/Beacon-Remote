import { useEffect, useState } from "react";
import { api, ApiError } from "./api.js";

export type Proof = { password: boolean; code: boolean; recent: boolean };

/**
 * What this account has to show before something that a borrowed browser must not do. Asked afresh each time the form
 * opens: a password or two-step sign-in may have been changed since.
 */
export function useProof(open = true): Proof | null {
  const [proof, setProof] = useState<Proof | null>(null);
  useEffect(() => {
    if (!open) return;
    let live = true;
    void Promise.all([
      api<{ password: boolean; recent: boolean }>("auth/methods"),
      api<{ enabled: boolean }>("mfa"),
    ])
      .then(([{ password, recent }, { enabled }]) => {
        if (live) setProof({ password, recent, code: enabled });
      })
      // Then both are asked for; the server decides in any case.
      .catch(() => {
        if (live) setProof({ password: true, code: true, recent: true });
      });
    return () => {
      live = false;
      // Not left for the next form: its field would show, and go again with what was typed in it.
      setProof(null);
    };
  }, [open]);
  return proof;
}

export function ProofFields({ proof }: { proof: Proof }) {
  return (
    <>
      {proof.password && (
        <label>
          Current password
          <input
            name="password"
            type="password"
            autoComplete="current-password"
            required
          />
        </label>
      )}
      {proof.code && (
        <label>
          Authenticator code
          <input name="code" autoComplete="one-time-code" required />
        </label>
      )}
      {!proof.password && !proof.recent && (
        <p className="note">Sign out and in again first.</p>
      )}
    </>
  );
}

export function proofOf(form: HTMLFormElement) {
  const data = new FormData(form);
  const password = String(data.get("password") ?? "");
  const code = String(data.get("code") ?? "").trim();
  return { ...(password ? { password } : {}), ...(code ? { code } : {}) };
}

/** An account without a password proves itself by having just signed in. */
export const proofFailure = (failure: unknown, otherwise: string) =>
  failure instanceof ApiError && failure.status === 403
    ? "Sign out and in again first."
    : failure instanceof ApiError && failure.status === 429
      ? "Too many tries. Wait a minute."
      : otherwise;
