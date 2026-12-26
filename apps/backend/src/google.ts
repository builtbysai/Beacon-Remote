// Google's authorization-code flow with PKCE (ADR 0075), asking only who the person is.
import { createHash } from "node:crypto";
import { z } from "zod";
import type { Config } from "./config.js";

export type GoogleIdentity = { subject: string; email: string };
export type Google = {
  /** Where to send the browser. */
  address(state: string, nonce: string, verifier: string): string;
  /** Trades the code for the person's identity; throws when anything does not fit. */
  identity(
    code: string,
    nonce: string,
    verifier: string,
  ): Promise<GoogleIdentity>;
};

const claims = z.object({
  iss: z.enum(["https://accounts.google.com", "accounts.google.com"]),
  aud: z.string(),
  sub: z.string().min(1).max(255),
  exp: z.number(),
  nonce: z.string(),
  email: z.email().max(254),
  email_verified: z.literal(true),
});

export function createGoogle(
  config: Config,
  request: typeof fetch = fetch,
): Google | null {
  const id = config.GOOGLE_CLIENT_ID;
  const secret = config.GOOGLE_CLIENT_SECRET;
  if (!id || !secret) return null;
  const callback = `${config.WEB_ORIGIN}/api/auth/google/callback`;
  return {
    address(state, nonce, verifier) {
      const url = new URL("https://accounts.google.com/o/oauth2/v2/auth");
      url.search = new URLSearchParams({
        client_id: id,
        redirect_uri: callback,
        response_type: "code",
        scope: "openid email",
        state,
        nonce,
        code_challenge: createHash("sha256")
          .update(verifier)
          .digest("base64url"),
        code_challenge_method: "S256",
        prompt: "select_account",
      }).toString();
      return url.href;
    },
    async identity(code, nonce, verifier) {
      const response = await request("https://oauth2.googleapis.com/token", {
        method: "POST",
        body: new URLSearchParams({
          client_id: id,
          client_secret: secret,
          redirect_uri: callback,
          grant_type: "authorization_code",
          code,
          code_verifier: verifier,
        }),
        signal: AbortSignal.timeout(10_000),
      });
      if (!response.ok) throw new Error(`Google refused (${response.status})`);
      const { id_token } = z
        .object({ id_token: z.string().max(8192) })
        .parse(await response.json());
      // The token comes straight from Google over TLS in answer to our secret, so its claims are checked and not its
      // signature (OpenID Connect Core 3.1.3.7, point 6). A token from a browser would need the signature too.
      const said = claims.parse(
        JSON.parse(
          Buffer.from(id_token.split(".")[1] ?? "", "base64url").toString(),
        ),
      );
      if (
        said.aud !== id ||
        said.nonce !== nonce ||
        said.exp * 1000 < Date.now() - 60_000
      )
        throw new Error("Google's answer is not for this sign-in");
      return { subject: said.sub, email: said.email.toLowerCase() };
    },
  };
}
