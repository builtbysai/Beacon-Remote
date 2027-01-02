// Passkey and emailed link in real Chrome against the real backend and a test database (ADR 0075). Chrome's virtual
// authenticator stands in for a fingerprint reader; mail is kept here, never sent. Run with tsx in the Remote workspace.
import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { createServer as portServer } from "node:net";
import { join, resolve } from "node:path";
import { createServer } from "vite";
import pg from "pg";
import { createApp } from "../../backend/src/app.ts";
import { applyMigrations } from "../../backend/src/migrations.ts";
import { openViewer } from "../../../scripts/acceptance/viewer.mjs";

const url = process.env.TEST_DATABASE_URL;
if (!url || !process.env.REMOTE_DEV_STATE_DIR)
  throw new Error("Enter the Remote workspace first");
assert.match(new URL(url).pathname, /_test$/);
const output = join(process.env.REMOTE_DEV_STATE_DIR, "sign-in-methods");
await mkdir(output, { recursive: true });
async function port() {
  const server = portServer();
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const value = server.address().port;
  await new Promise((done) => server.close(done));
  return value;
}
const [web, back] = [await port(), await port()];
const origin = `http://localhost:${web}`;
const pool = new pg.Pool({ connectionString: url });
await applyMigrations(pool);
const sent = [];
const app = await createApp(
  pool,
  {
    DATABASE_URL: url,
    WEB_ORIGIN: origin,
    NODE_ENV: "test",
    HOST: "127.0.0.1",
    PORT: back,
    SESSION_SECRET: randomBytes(32).toString("hex"),
    RESEND_API_KEY: "test-key-not-real",
    MAIL_FROM: "Beacon Remote <no-reply@example.test>",
    PUBLIC_SIGNUP: "true",
    SIGNUPS_PER_DAY: 10000,
    GOOGLE_CLIENT_ID: "remote-client-id",
    GOOGLE_CLIENT_SECRET: "remote-client-secret",
  },
  { mailer: { send: async (mail) => void sent.push(mail) } },
);
await app.listen({ host: "127.0.0.1", port: back });
const vite = await createServer({
  configFile: false,
  root: resolve(import.meta.dirname, ".."),
  server: {
    host: "localhost",
    port: web,
    strictPort: true,
    proxy: { "/api": `http://127.0.0.1:${back}` },
  },
});
const email = `${randomUUID()}@example.test`;
let browser;
try {
  await vite.listen();
  browser = await openViewer({ origin, cookie: "none", port: await port() });
  const wait = async (expression) => {
    for (let i = 0; i < 100; i++) {
      if (await browser.evaluate(`Boolean(${expression})`)) return;
      await new Promise((done) => setTimeout(done, 100));
    }
    throw new Error(
      `Timed out: ${expression}\n${await browser.evaluate("document.body.innerText.slice(0,600)")}`,
    );
  };
  const button = (text) =>
    `[...document.querySelectorAll('button')].find((b)=>b.textContent.trim()===${JSON.stringify(text)}&&!b.disabled&&b.offsetParent)`;
  const click = async (text) => {
    await wait(button(text));
    const place = () =>
      browser.evaluate(
        `(()=>{const el=${button(text)};if(!el)return null;el.scrollIntoView({block:'center',behavior:'instant'});const r=el.getBoundingClientRect();return{x:r.x+r.width/2,y:r.y+r.height/2}})()`,
      );
    // The page may still be loading other parts, which moves the button: click once it stands still.
    let at = await place();
    for (let still = 0, tries = 0; still < 3; tries++) {
      if (tries === 100) throw new Error(`"${text}" keeps moving`);
      await new Promise((done) => setTimeout(done, 100));
      const now = await place();
      still = now && at && now.x === at.x && now.y === at.y ? still + 1 : 0;
      at = now;
    }
    for (const type of ["mousePressed", "mouseReleased"])
      await browser.command("Input.dispatchMouseEvent", {
        type,
        ...at,
        button: "left",
        clickCount: 1,
      });
  };
  const shot = async (name) =>
    writeFile(
      join(output, `${name}.png`),
      Buffer.from(
        (await browser.command("Page.captureScreenshot", { format: "png" }))
          .result.data,
        "base64",
      ),
    );
  await browser.command("WebAuthn.enable", {});
  await browser.command("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });

  await browser.goto(`${origin}/#signin`);
  await wait(button("Continue with Google"));
  await shot("1-sign-in");
  await browser.evaluate(
    "document.querySelector('.sign-in-methods input[name=email]').focus()",
  );
  await browser.command("Input.insertText", { text: email });
  await click("Email me a sign-in link");
  await wait("document.body.innerText.includes('a link is on its way')");
  const link = /http\S+#login=\S+/.exec(sent.at(-1).text)[0];
  await browser.goto("about:blank");
  await browser.goto(link);
  await wait(button("Sign in"));
  assert.equal(await browser.evaluate("location.hash"), "", "token removed");
  await shot("2-emailed-link");
  await click("Sign in");
  await wait("document.querySelector('.workspace-summary')");

  await browser.evaluate("location.hash='settings'");
  await click("Add a passkey");
  // It is named before it is made; the suggestion is this device and browser.
  await wait("document.querySelector('#passkey-new-name')?.value");
  await click("Create passkey");
  await wait("document.body.innerText.includes('Passkey added')");
  await click("Rename");
  await browser.evaluate(
    "(()=>{const field=document.querySelector('.passkey-name input');field.focus();field.select();return true})()",
  );
  await browser.command("Input.insertText", { text: "Test laptop" });
  await click("Save");
  await wait("document.body.innerText.includes('Test laptop')");
  await shot("3-settings");

  // Another day: signed out, then in again with only the passkey.
  await browser.evaluate(
    "fetch('/api/logout',{method:'POST',headers:{'Content-Type':'application/json'},body:'{}'}).then(()=>true)",
  );
  await browser.goto("about:blank");
  await browser.goto(`${origin}/#signin`);
  // Chrome offers passkeys in the address field, so the browser's own window is only a quiet link.
  await wait(
    "document.querySelector('.sign-in-methods input[name=email]')?.autocomplete === 'username webauthn'",
  );
  assert.equal(
    await browser.evaluate(`Boolean(${button("Sign in with a passkey")})`),
    false,
  );
  await click("Use a passkey");
  await wait("document.querySelector('.workspace-summary')");

  await browser.evaluate(
    "fetch('/api/logout',{method:'POST',headers:{'Content-Type':'application/json'},body:'{}'}).then(()=>true)",
  );
  await browser.goto("about:blank");
  await browser.goto(`${origin}/#google=connect-first`);
  await wait("document.body.innerText.includes('then connect Google')");
  await click("Use a password");
  await wait("document.querySelector('.login input[name=password]')");
  await shot("4-password");
  console.log("passed; screenshots in", output);
} finally {
  await browser?.close();
  await vite.close();
  await app.close();
  await pool.query("DELETE FROM accounts WHERE email=$1", [email]);
  await pool.end();
}
