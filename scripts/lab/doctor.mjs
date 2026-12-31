// Lab doctor: says exactly which layer between this PC and Beacon on the lab laptop works, instead of guessing from
// one failed SSH attempt. Read-only: it changes nothing on either machine.
//
//   node scripts/lab/doctor.mjs            (after Enter-Workspace, with the lab backend running if you want its view)
//
// Layers, in order: the cable address answers ping; the SSH port accepts a connection; SSH completes a login (tried
// several times with growing timeouts, because the cable link resets now and then); the lab backend is healthy here
// and reachable from the laptop (the reverse tunnel); and what the backend knows about the lab computer (online,
// locked or signed out, sign-in service ready). The last line says what to do next.
import { execFile, spawn } from "node:child_process";
import { createConnection } from "node:net";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";

const exec = promisify(execFile);
const address = process.env.LAB_ADDRESS ?? "10.77.0.2";
const hosts = (process.env.LAB_HOSTS ?? "beacon-surfiena-link,beacon-surfiena")
  .split(",")
  .filter((host) => /^[a-z0-9][a-z0-9.-]*$/i.test(host));
const api = "http://127.0.0.1:3012";
const results = [];
const report = (layer, ok, detail = "") => {
  results.push({ layer, ok });
  console.log(
    `${ok ? "ok  " : "FAIL"} ${layer}${detail ? ` — ${detail}` : ""}`,
  );
  return ok;
};

async function ping() {
  try {
    const { stdout } = await exec("ping", ["-n", "1", "-w", "1500", address], {
      windowsHide: true,
    });
    return /TTL=/i.test(stdout);
  } catch {
    return false;
  }
}
function port(host, number, ms = 3000) {
  return new Promise((resolve) => {
    const socket = createConnection({ host, port: number });
    const done = (value) => {
      socket.destroy();
      resolve(value);
    };
    socket.setTimeout(ms, () => done(false));
    socket.once("connect", () => done(true));
    socket.once("error", () => done(false));
  });
}
function ssh(host, command, timeout) {
  return new Promise((resolve) => {
    const child = spawn(
      "ssh",
      [
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        `ConnectTimeout=${timeout}`,
        host,
        command,
      ],
      { windowsHide: true },
    );
    let out = "",
      err = "";
    child.stdout.on("data", (chunk) => (out += chunk));
    child.stderr.on("data", (chunk) => (err += chunk));
    child.once("error", () =>
      resolve({ ok: false, out, err: "ssh not found" }),
    );
    child.once("close", (code) => resolve({ ok: code === 0, out, err }));
  });
}
async function sshWithRetries(host) {
  let last = "";
  for (const timeout of [5, 10, 20]) {
    const result = await ssh(host, "echo beacon-lab-ok", timeout);
    if (result.ok && result.out.includes("beacon-lab-ok"))
      return { ok: true, note: `logged in (timeout ${timeout}s)` };
    last = (result.err.trim().split("\n").pop() ?? "").slice(0, 120);
  }
  return { ok: false, note: last || "no answer" };
}
async function labSession() {
  const state = process.env.REMOTE_DEV_STATE_DIR;
  if (!state) return null;
  try {
    return JSON.parse(
      await readFile(join(state, "lab-development", "session.json"), "utf8"),
    );
  } catch {
    return null;
  }
}

const pinged = report(`ping ${address}`, await ping());
const opened = report(`SSH port ${address}:22`, await port(address, 22));
const logins = {};
for (const host of hosts) {
  const login = await sshWithRetries(host);
  logins[host] = login.ok;
  report(`SSH login ${host}`, login.ok, login.note);
}
const working = hosts.find((host) => logins[host]);
const backend = await fetch(`${api}/health`, {
  signal: AbortSignal.timeout(2000),
})
  .then((response) => response.ok)
  .catch(() => false);
report(
  "lab backend on this PC",
  backend,
  backend ? api : "start lab-development.ts",
);
let tunnel = false;
if (working && backend) {
  tunnel = (
    await ssh(working, `curl.exe -fsS --max-time 3 -o NUL ${api}/health`, 10)
  ).ok;
  report(
    "laptop reaches the lab backend (tunnel)",
    tunnel,
    tunnel ? `over ${working}` : "run: node scripts/lab/tunnel.mjs keep",
  );
}
const session = backend ? await labSession() : null;
if (session) {
  const headers = {
    origin: session.origin,
    cookie: `remote_session=${session.cookie}; __Host-remote_session=${session.cookie}`,
  };
  const machines = await fetch(`${session.origin}/api/machines`, {
    headers,
    signal: AbortSignal.timeout(3000),
  })
    .then((response) => (response.ok ? response.json() : null))
    .catch(() => null);
  // The lab session is minted when lab-development.ts starts; once it expires every viewer run sees the sign-in page.
  report(
    "lab test account signed in",
    machines !== null,
    machines !== null
      ? `${(machines.machines ?? []).length} computer(s)`
      : "the lab session expired: restart lab-development.ts (same LAB_SCHEMA)",
  );
  for (const machine of machines?.machines ?? []) {
    if (machine.revokedAt) continue;
    const authority = await fetch(
      `${session.origin}/api/machines/${machine.id}/signin-authority`,
      { headers, signal: AbortSignal.timeout(3000) },
    )
      .then((response) => (response.ok ? response.json() : null))
      .catch(() => null);
    console.log(
      `info ${machine.name}: ${machine.online ? "desktop online" : "desktop offline"}, ${machine.bootState ?? "no boot report"}` +
        (authority
          ? `; Windows ${authority.state}, sign-in service ${authority.endpointReady ? "ready" : authority.wakeable ? "waiting at the lock picture" : "not ready"}`
          : ""),
    );
  }
}

const advice = !pinged
  ? "The laptop does not answer on the cable: check it is on and the cable adapter is up."
  : !opened
    ? "The laptop answers but its SSH service is not listening: it may still be starting up."
    : !working
      ? "SSH accepts connections but no login completed: retry in a minute (the cable link resets now and then); if it persists, restart the OpenSSH service on the laptop."
      : !backend
        ? "Start the lab backend here (lab-development.ts with LAB_SCHEMA)."
        : !tunnel
          ? "Start the tunnel keeper: node scripts/lab/tunnel.mjs keep"
          : "Everything between this PC and the laptop works.";
console.log(`\n${advice}`);
// One working SSH route is enough (Tailscale is the fallback for the cable).
process.exitCode = results.every(
  (result) => result.ok || (result.layer.startsWith("SSH login") && working),
)
  ? 0
  : 1;
