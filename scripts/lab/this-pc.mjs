// Latency on this one computer: a disposable Beacon host on this desktop, watched by a headless Chrome beside it over
// loopback. No second computer, no service: this is the ordinary signed-in (attended) path, not the sign-in connection
// (ADR 0068), and there is no real network, so it shows Beacon's own part and never stands in for a lab run.
//
//   node scripts/lab/this-pc.mjs [--keys 30]
//
// Run it with nothing else busy: an emulator or a build on the same processor more than doubles the result.
// Needs lab-development.ts running with REMOTE_DEV_STATE_DIR and REMOTE_LOCAL_ACCOUNTS_DIR on throwaway folders, and
// `cargo build --release`. The host's identity lives in a temporary profile that is deleted at the end; an installed
// Beacon host is not touched. The sharing card shows while it runs.
//
// Input safety: one click, only where this script's own window is on top, then only the Right arrow, only while this script's own window (latency-target.ps1) is in
// front; the check runs before every key and a different front window ends the run.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { openViewer } from "../acceptance/viewer.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "../..");
const state = process.env.REMOTE_DEV_STATE_DIR;
if (process.platform !== "win32" || !state)
  throw new Error("Windows and REMOTE_DEV_STATE_DIR (throwaway) required");
const asked = process.argv.indexOf("--keys");
const keys = asked < 0 ? 30 : Number(process.argv[asked + 1]);
if (!Number.isInteger(keys) || keys < 5 || keys > 200)
  throw new Error("--keys takes 5 to 200");
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const read = async (name) =>
  JSON.parse(await readFile(join(state, "lab-development", name), "utf8"));
const session = await read("session.json");
const profile = await mkdtemp(join(tmpdir(), "beacon-this-pc-"));
const env = { ...process.env, LOCALAPPDATA: profile };
const agent = resolve(
  root,
  process.env.BEACON_RELEASE_DIR ?? "target/release",
  "beacon-remote-agent.exe",
);
const children = [];
const start = (program, args, options) => {
  const child = spawn(program, args, { windowsHide: true, ...options });
  children.push(child);
  return child;
};
async function run(args, input = "") {
  const child = spawn(agent, args, { env, windowsHide: true });
  let out = "";
  child.stdout.on("data", (data) => (out += data));
  child.stderr.on("data", (data) => (out += data));
  child.stdin.end(input);
  const [code] = await once(child, "exit");
  if (code !== 0) throw new Error(`agent ${args[0]} exited ${code}: ${out}`);
}
const name = `THIS-PC-${Date.now().toString(36)}`;
const powershell = "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";
const flags = ["-NoProfile", "-ExecutionPolicy", "Bypass"];

// Answers each question with the titles of the window in front and of the one at the centre of the main screen.
const guard = start(
  powershell,
  [
    ...flags,
    "-Command",
    `Add-Type -AssemblyName System.Windows.Forms; Add-Type -Namespace Lab -Name Front -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(long p); [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f); [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);'; [void][Lab.Front]::SetProcessDPIAware(); $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $centre = ([long][int]($b.Height / 2) -shl 32) -bor [long][int]($b.Width / 2); function Title($h) { $s = New-Object Text.StringBuilder 256; [void][Lab.Front]::GetWindowText($h, $s, 256); $s.ToString() }; while ($null -ne [Console]::In.ReadLine()) { [Console]::Out.WriteLine((ConvertTo-Json -Compress @{ front = (Title ([Lab.Front]::GetForegroundWindow())); centre = (Title ([Lab.Front]::GetAncestor([Lab.Front]::WindowFromPoint($centre), 2))) })); [Console]::Out.Flush() }`,
  ],
  { stdio: ["pipe", "pipe", "ignore"] },
);
const answers = createInterface({ input: guard.stdout })[
  Symbol.asyncIterator
]();
const windows = async () => {
  guard.stdin.write("\n");
  return JSON.parse((await answers.next()).value);
};
const ours = (title) => String(title).includes("beacon-latency");
const targetInFront = async () => ours((await windows()).front);

let viewer;
try {
  // A code of its own: the fixture only refreshes pairing.json until the first computer pairs.
  const made = await fetch(`${session.api}/api/enrollments`, {
    method: "POST",
    headers: {
      origin: session.origin,
      cookie: `remote_session=${session.cookie}; __Host-remote_session=${session.cookie}`,
      "content-type": "application/json",
    },
    body: "{}",
  });
  if (!made.ok) throw new Error(`No pairing code: ${made.status}`);
  const { code } = await made.json();
  await run(["pair"], `${session.api}\n${name}\n${code}\n`);
  await run(["access", "trusted", "--control"]);
  start(join(dirname(agent), "beacon-remote-host.exe"), ["--background"], {
    env,
    stdio: "ignore",
  });
  viewer = await openViewer({
    origin: session.origin,
    cookie: session.cookie,
    allInterfaces: true,
  });
  const { command, evaluate, goto } = viewer;
  await command("Page.enable", {});
  await command("Page.addScriptToEvaluateOnNewDocument", {
    source: `(() => { const Original = window.RTCPeerConnection; window.__peers = []; window.RTCPeerConnection = function (...args) { const peer = new Original(...args); window.__peers.push(peer); return peer; }; window.RTCPeerConnection.prototype = Original.prototype; Object.setPrototypeOf(window.RTCPeerConnection, Original); })();`,
  });
  await goto(`${session.origin}/#computers`);
  // This run's computer by name, whatever else is paired to the fixture.
  const connect = `(() => { for (const b of document.querySelectorAll("button")) { if (b.textContent.trim() !== "Connect" || b.disabled) continue; let e = b; while (e && !e.textContent.includes("${name}")) e = e.parentElement; if (e && [...e.querySelectorAll("button")].filter((o) => o.textContent.trim() === "Connect").length === 1) { b.click(); return true; } } return false; })()`;
  let clicked = 0;
  for (let i = 0; i < 40 && !clicked; i++) {
    if (await evaluate(connect)) clicked = Date.now();
    else await pause(500);
  }
  if (!clicked) throw new Error("No Connect button");
  const playing = `(document.querySelector("video")?.videoWidth ?? 0) > 0`;
  let shown = 0;
  for (let i = 0; i < 200 && !shown; i++) {
    if (await evaluate(playing)) shown = Date.now();
    else await pause(100);
  }
  if (!shown)
    throw new Error(
      `No picture: ${await evaluate("document.body.innerText.slice(0, 600)")}`,
    );
  console.log(`Connect to picture ${shown - clicked} ms`);

  start(
    powershell,
    [
      ...flags,
      "-WindowStyle",
      "Hidden",
      "-File",
      join(here, "latency-target.ps1"),
      "-TopMost",
    ],
    { stdio: "ignore" },
  );
  let ready = false;
  for (let i = 0; i < 20 && !ready; i++) {
    await pause(500);
    const { front, centre } = await windows();
    ready = ours(front);
    // Windows may refuse the front to a new window: one click on it through the viewer, only where it is on top.
    if (!ready && ours(centre)) {
      const at = await evaluate(
        `(() => { const b = document.querySelector("video").getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; })()`,
      );
      for (const type of ["mousePressed", "mouseReleased"])
        await command("Input.dispatchMouseEvent", {
          type,
          ...at,
          button: "left",
          clickCount: 1,
        });
    }
  }
  if (!ready)
    throw new Error(
      `The test window did not come to the front: ${JSON.stringify(await windows())}`,
    );
  await evaluate(`(() => {
    const v = document.querySelector("video");
    v.closest("[tabindex]")?.focus(); v.focus();
    const c = document.createElement("canvas"); c.width = 128; c.height = 72;
    const g = c.getContext("2d", { willReadFrequently: true });
    const grab = () => { g.drawImage(v, 0, 0, 128, 72); return g.getImageData(0, 0, 128, 72).data; };
    window.__arm = () => {
      window.__result = null;
      const base = grab(); let t0 = 0;
      addEventListener("keydown", () => { t0 = performance.now(); }, { capture: true, once: true });
      const step = (now, meta) => {
        if (t0) {
          const d = grab(); let changed = 0;
          for (let i = 0; i < d.length; i += 4)
            if (Math.abs(d[i] - base[i]) + Math.abs(d[i + 1] - base[i + 1]) + Math.abs(d[i + 2] - base[i + 2]) > 90) changed++;
          if (changed >= 2000) { window.__result = { ms: now - t0, arrived: meta.receiveTime ? meta.receiveTime - t0 : null }; return; }
        }
        v.requestVideoFrameCallback(step);
      };
      v.requestVideoFrameCallback(step);
      return true;
    };
    return true;
  })()`);
  const samples = [];
  const arrivals = [];
  let missed = 0;
  let inARow = 0;
  for (let i = 0; i < keys; i++) {
    await evaluate("window.__arm()");
    if (!(await targetInFront()))
      throw new Error("Another window came to the front; stopped typing");
    for (const type of ["rawKeyDown", "keyUp"])
      await command("Input.dispatchKeyEvent", {
        type,
        key: "ArrowRight",
        code: "ArrowRight",
        windowsVirtualKeyCode: 39,
      });
    let outcome = null;
    for (let wait = 0; wait < 40 && !outcome; wait++) {
      await pause(50);
      outcome = await evaluate("window.__result");
    }
    if (outcome) {
      samples.push(outcome.ms);
      if (outcome.arrived !== null) arrivals.push(outcome.arrived);
      inARow = 0;
    } else {
      missed++;
      if (++inARow === 5)
        throw new Error(
          "Five keys in a row changed nothing; stopped (is the sharing card up?)",
        );
    }
    await pause(250 + Math.random() * 200);
  }
  const at = (list, q) => {
    const sorted = [...list].sort((a, b) => a - b);
    return sorted.length
      ? Math.round(
          sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))],
        )
      : "?";
  };
  console.log(
    `keystroke to picture: median ${at(samples, 0.5)} ms, p90 ${at(samples, 0.9)} ms, best ${at(samples, 0)} ms (${samples.length} of ${keys}, ${missed} missed)`,
  );
  console.log(`keystroke to frame arrival: median ${at(arrivals, 0.5)} ms`);
  console.log(
    await evaluate(`(async () => {
      const peer = window.__peers.find((p) => p.connectionState === "connected");
      if (!peer) return "no connection statistics";
      const out = {};
      (await peer.getStats()).forEach((s) => {
        if (s.type === "candidate-pair" && s.nominated && s.state === "succeeded") out.networkRttMs = s.currentRoundTripTime * 1000;
        if (s.type === "inbound-rtp" && s.kind === "video") Object.assign(out, { size: s.frameWidth + "x" + s.frameHeight, fps: s.framesPerSecond, dropped: s.framesDropped, lost: s.packetsLost, decoder: s.decoderImplementation, decodeMs: 1000 * s.totalDecodeTime / s.framesDecoded, jitterBufferMs: 1000 * s.jitterBufferDelay / s.jitterBufferEmittedCount });
      });
      return JSON.stringify(out);
    })()`),
  );
  if (samples.length < keys * 0.6) process.exitCode = 1;
} finally {
  await viewer?.close().catch((error) => console.error(error.message));
  for (const child of children) child.kill();
  await pause(1500);
  // Only this run's own temporary profile, which mkdtemp created above.
  await rm(profile, {
    recursive: true,
    force: true,
    maxRetries: 10,
    retryDelay: 200,
  });
}
