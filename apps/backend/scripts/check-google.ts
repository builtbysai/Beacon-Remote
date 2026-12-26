// Asks Google whether a downloaded OAuth client works, printing neither its id nor its secret.
// Usage: tsx scripts/check-google.ts <client JSON> <web origin>
import { readFile } from "node:fs/promises";
import { randomBytes } from "node:crypto";
import type { Config } from "../src/config.js";
import { createGoogle } from "../src/google.js";

const [file, origin] = process.argv.slice(2);
if (!file || !origin)
  throw new Error("Give the client JSON and the web origin");
const { web } = JSON.parse(await readFile(file, "utf8")) as {
  web: { client_id: string; client_secret: string; redirect_uris?: string[] };
};
const callback = `${origin}/api/auth/google/callback`;
console.log("callback listed:", web.redirect_uris?.includes(callback) === true);
const post = async (secret: string) => {
  const response = await fetch("https://oauth2.googleapis.com/token", {
    method: "POST",
    body: new URLSearchParams({
      client_id: web.client_id,
      client_secret: secret,
      redirect_uri: callback,
      grant_type: "authorization_code",
      code: "not-a-code",
    }),
  });
  return ((await response.json()) as { error?: string }).error;
};
// A made-up code: Google names the client's fault first, so "invalid_grant" means the client was accepted.
console.log("with this secret:", await post(web.client_secret));
console.log("with a wrong secret:", await post("wrong"));
const google = createGoogle({
  WEB_ORIGIN: origin,
  GOOGLE_CLIENT_ID: web.client_id,
  GOOGLE_CLIENT_SECRET: web.client_secret,
} as Config)!;
const random = () => randomBytes(32).toString("base64url");
const page = await fetch(google.address(random(), random(), random()), {
  redirect: "follow",
});
const landed = new URL(page.url);
console.log(
  "sign-in page:",
  page.status,
  landed.origin + landed.pathname.replace(/\/[A-Za-z0-9_-]{30,}/g, "/…"),
);
console.log("sign-in page refused:", landed.pathname.includes("/oauth/error"));
