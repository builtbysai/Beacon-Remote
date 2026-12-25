// End-to-end lab run: locked Windows → Connect → password prompt → password typed through the viewer → desktop, with
// timings and the lab laptop's own log lines, in one command. Uses an isolated headless Chrome signed in to the lab
// fixture (never the person's browser) and the BeaconTest account, whose password is read from the private lab file
// and never printed. Run `node scripts/lab/doctor.mjs` first if anything is unreachable.
//
//   node scripts/lab/e2e.mjs [--keep-locked] [--headed] [--file] [--clipboard] [--relock]
//
// --file sends a file over the one connection (needs `access files on` in BeaconTest's session); --clipboard asks for
// the owner's clipboard approval and cancels it (with --approve it waits for a person to click Allow on the laptop and
// then sends); --relock locks again from the desktop; --shot FILE saves the viewer page as a PNG at the end.
//
// --devices: sound, shared folders and the camera (devices.mjs); LAB_CAMERA_TOOL is a built see_camera.exe.
//
// Needs: Enter-Workspace, the lab backend (lab-development.ts) and the tunnel (tunnel.mjs keep), LAB_REMOTE_ROOT for
// the BeaconTest lab folder on the laptop, and LAB_SIGNIN_LOG (the supervisor log path on the laptop).
import { execFile } from "node:child_process";
import { readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { openViewer } from "../acceptance/viewer.mjs";
import { checkDevices } from "./devices.mjs";

const exec = promisify(execFile);
const state = process.env.REMOTE_DEV_STATE_DIR;
const secrets = process.env.BEACON_PRIVATE_DIR;
const signinLog = process.env.LAB_SIGNIN_LOG;
if (!state || !secrets || !process.env.LAB_REMOTE_ROOT || !signinLog) {
  console.error(
    "Enter the workspace and set LAB_REMOTE_ROOT and LAB_SIGNIN_LOG (supervisor.log path on the laptop).",
  );
  process.exit(2);
}
// Another test computer (the virtual one, New-LabVm.ps1): its SSH alias, its name in Beacon and its account file.
const host = process.env.LAB_HOST ?? "beacon-surfiena-link";
const computer = process.env.LAB_COMPUTER ?? "SURFIENA-TEST";
const headed = process.argv.includes("--headed");
const session = JSON.parse(
  await readFile(join(state, "lab-development", "session.json"), "utf8"),
);
// Written by PowerShell, so it may start with a byte-order mark.
const password = JSON.parse(
  (
    await readFile(
      process.env.LAB_ACCOUNT_FILE ??
        join(secrets, "remote", "lab", "surfiena-test-account.json"),
      "utf8",
    )
  ).replace(/^\uFEFF/, ""),
).password;
const started = Date.now();
const at = () => ((Date.now() - started) / 1000).toFixed(1);
const marks = {};
const mark = (name) => {
  marks[name] = Number(at());
  console.log(`${at().padStart(6)} s  ${name}`);
};
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(what, test, seconds) {
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    if (await test().catch(() => false)) return true;
    await pause(500);
  }
  throw new Error(`Timed out after ${seconds} s waiting for ${what}`);
}
const lab = (...args) =>
  exec("node", ["scripts/lab/lab.mjs", ...args], { windowsHide: true });

// --boot: the laptop has just started and nobody is signed in, so there is nothing to lock.
const boot = process.argv.includes("--boot");
// --from-signin: the laptop is already at the sign-in screen (after a restart, with the test account shown); sign in
// from there without locking first. Check the screen with --boot --shot before using it.
const fromSignin = process.argv.includes("--from-signin");
// --unlocked: the test account is signed in and unlocked; Connect must open the one connection (ADR 0068 stage 3) on
// its desktop, with no password and no second connection.
const unlocked = process.argv.includes("--unlocked");
// 1. Lock the test account's session, as a person walking away would.
if (!boot && !fromSignin && !unlocked) {
  await lab(
    "launch",
    "C:/Windows/System32/rundll32.exe",
    "user32.dll,LockWorkStation",
  );
  mark("locked");
  await pause(8000);
}

const viewer = await openViewer({
  origin: session.origin,
  cookie: session.cookie,
  headless: !headed,
  // --cable: let the lab browser use the direct cable, as two computers on one network would.
  allInterfaces: process.argv.includes("--cable"),
  testCamera: process.argv.includes("--devices"),
});
let result = "fail";
try {
  const { command, evaluate, goto, clickText } = viewer;
  // Page errors and console errors are kept so a failed run can say what the viewer hit.
  await command("Page.addScriptToEvaluateOnNewDocument", {
    source: `window.__labErrors = []; addEventListener("error", (e) => __labErrors.push(String(e.message))); addEventListener("unhandledrejection", (e) => __labErrors.push(String(e.reason))); const original = console.error; console.error = (...a) => { __labErrors.push(a.map(String).join(" ")); original(...a); };`,
  });
  // --no-direct: keep the browser's own video path (ADR 0071's direct path off), to compare the two.
  if (process.argv.includes("--no-direct")) {
    await command("Page.enable", {});
    await command("Page.addScriptToEvaluateOnNewDocument", {
      source: `try { localStorage.setItem("beacon-direct-video", "off"); } catch {}`,
    });
  }
  if (process.argv.includes("--latency") || process.argv.includes("--timeline"))
    await command("Page.enable", {});
  if (process.argv.includes("--latency"))
    // Keep the page's peer connections reachable for their transport statistics (this headless lab browser only).
    await command("Page.addScriptToEvaluateOnNewDocument", {
      source: `(() => { const Original = window.RTCPeerConnection; window.__peers = []; window.RTCPeerConnection = function (...args) { const peer = new Original(...args); window.__peers.push(peer); return peer; }; window.RTCPeerConnection.prototype = Original.prototype; Object.setPrototypeOf(window.RTCPeerConnection, Original); window.__added = []; const add = Original.prototype.addIceCandidate; Original.prototype.addIceCandidate = function (candidate) { const text = String(candidate?.candidate ?? ""); const parts = text.split(" "); window.__added.push((parts[7] ?? "?") + " " + (parts[4] ?? "?")); return add.apply(this, arguments).catch((error) => { window.__added.push("rejected: " + error.message); throw error; }); }; })();`,
    });
  // --timeline: where the time from Connect to the first picture goes, in milliseconds, as this page sees it (peer
  // created, ICE checking and connected, first video bytes, first decoded frame).
  if (process.argv.includes("--timeline"))
    await command("Page.addScriptToEvaluateOnNewDocument", {
      source: `(() => { window.__timeline = {}; const at = (name) => { if (!(name in __timeline)) __timeline[name] = performance.now(); }; const Original = window.RTCPeerConnection; window.RTCPeerConnection = function (...args) { const peer = new Original(...args); at("peer created"); peer.addEventListener("signalingstatechange", () => at("signaling " + peer.signalingState)); peer.addEventListener("icegatheringstatechange", () => at("gathering " + peer.iceGatheringState)); peer.addEventListener("iceconnectionstatechange", () => at("ice " + peer.iceConnectionState)); peer.addEventListener("connectionstatechange", () => at("peer " + peer.connectionState)); peer.addEventListener("track", () => at("track")); const poll = setInterval(async () => { if (peer.connectionState === "closed") return clearInterval(poll); try { const stats = await peer.getStats(); stats.forEach((s) => { if (s.type === "inbound-rtp" && s.kind === "video") { if (s.bytesReceived > 0) at("first video bytes"); if (s.keyFramesDecoded > 0) at("first keyframe decoded"); if (s.framesDecoded > 0) at("first frame decoded"); } if (s.type === "candidate-pair" && s.state === "succeeded" && s.nominated) at("pair nominated"); }); } catch {} }, 25); return peer; }; window.RTCPeerConnection.prototype = Original.prototype; Object.setPrototypeOf(window.RTCPeerConnection, Original); })();`,
    });
  await goto(`${session.origin}/#computers`);
  await until(
    "the computer list",
    () =>
      evaluate(`document.body.innerText.includes(${JSON.stringify(computer)})`),
    20,
  );
  if (!(await clickText("Connect"))) throw new Error("No Connect button");
  mark("Connect clicked");
  if (process.argv.includes("--timeline"))
    await evaluate(`(window.__connectAt = performance.now(), true)`);
  // --expect-other-user: another account is signed in at the laptop; Connect must say so at once.
  if (process.argv.includes("--expect-other-user")) {
    await until(
      "the someone-else message",
      () =>
        evaluate(
          `document.body.innerText.includes("Someone else is signed in")`,
        ),
      10,
    );
    mark("Connect says someone else is signed in");
    result = "pass";
    throw new Error("boot check complete");
  }
  const video = `document.querySelector(".signin-view video, .live-view video")`;
  await until(
    "a live picture",
    () =>
      evaluate(
        `(() => { const v = ${video}; return !!v && v.videoWidth > 0 && v.readyState >= 2; })()`,
      ),
    45,
  );
  mark("first picture");
  if (process.argv.includes("--timeline")) {
    const line = await evaluate(
      `(() => { const t = window.__timeline ?? {}; const start = window.__connectAt ?? 0; return Object.entries(t).sort((a, b) => a[1] - b[1]).map(([k, v]) => (v - start).toFixed(0).padStart(6) + " ms  " + k).join("\\n"); })()`,
    );
    console.log(`        timeline from Connect:\n${line}`);
  }
  if (unlocked) {
    const path = await evaluate(`(() => {
      if (document.querySelector(".live-view:not(.signin-view)[data-state='viewing']")) return "desktop view (second connection)";
      return document.querySelector(".signin-view") ? "one connection" : "unknown";
    })()`);
    mark(`unlocked desktop: ${path}`);
    if (path !== "one connection")
      throw new Error(
        "Connect to an unlocked computer did not use the one connection",
      );
    await until(
      "the Desktop label",
      () =>
        evaluate(
          `document.querySelector(".signin-view .viewer-identity-text span")?.textContent === "Desktop"`,
        ),
      15,
    );
    mark("desktop shown: same view (one connection)");
  }
  if (boot) {
    // After a cold boot: the sign-in screen is reachable with nobody signed in. Nothing is typed, because the screen
    // may be showing another account than the test one.
    const shotAt = process.argv.indexOf("--shot");
    if (shotAt > 0) {
      const { result: shot } = await command("Page.captureScreenshot", {
        format: "png",
      });
      await writeFile(
        process.argv[shotAt + 1],
        Buffer.from(shot.data, "base64"),
      );
    }
    result = "pass";
    throw new Error("boot check complete");
  }
  // Locked: wake the prompt, type the password, wait for the desktop (skipped when it is already unlocked).
  const signIn = async () => {
    const centre = await evaluate(
      `(() => { const r = ${video}.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`,
    );
    const click = async () => {
      for (const type of ["mousePressed", "mouseReleased"])
        await command("Input.dispatchMouseEvent", {
          type,
          x: centre.x,
          y: centre.y,
          button: "left",
          clickCount: 1,
        });
    };
    // A click raises the password prompt from the lock picture and focuses the viewer.
    await click();
    await pause(3000);
    await click();
    await pause(1000);
    mark("prompt raised");
    // --prompt-shot FILE: save the password prompt and stop, typing nothing (to see whose prompt it is first).
    const promptShot = process.argv.indexOf("--prompt-shot");
    if (promptShot > 0) {
      await pause(1500);
      const { result: shot } = await command("Page.captureScreenshot", {
        format: "png",
      });
      await writeFile(
        process.argv[promptShot + 1],
        Buffer.from(shot.data, "base64"),
      );
      result = "pass";
      throw new Error("boot check complete");
    }
    // Type only into the test account's prompt. An idle sign-in screen falls back to the last signed-in account,
    // which may be the owner's, so ask Windows which account the screen has selected and refuse anything else.
    // (--prompt-checked: a person picked the Beacon Test tile and a --prompt-shot confirmed it.)
    if (!process.argv.includes("--prompt-checked")) {
      const script =
        "$s=(Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Authentication\\LogonUI').SelectedUserSID;" +
        "(New-Object System.Security.Principal.SecurityIdentifier $s).Translate([System.Security.Principal.NTAccount]).Value";
      const { stdout: selected } = await exec(
        "ssh",
        [
          host,
          `powershell -NoProfile -EncodedCommand ${Buffer.from(script, "utf16le").toString("base64")}`,
        ],
        { windowsHide: true },
      ).catch(() => ({ stdout: "" }));
      // (PowerShell may add progress records around the name, so look for the account on a line of its own.)
      if (!/^[^\\\s]+\\BeaconTest\s*$/im.test(selected))
        throw new Error(
          `The sign-in screen has another account selected (${selected.match(/^[^\\\s<#]+\\\S+$/m)?.[0] ?? "unknown"}); typed nothing`,
        );
      mark("prompt is the test account's");
    }
    for (const character of password) {
      const upper = /[A-Z]/.test(character);
      const code = /[a-z]/i.test(character)
        ? `Key${character.toUpperCase()}`
        : /\d/.test(character)
          ? `Digit${character}`
          : "";
      if (!code)
        throw new Error(
          "The lab password has a character this runner does not type",
        );
      const base = {
        key: character,
        code,
        windowsVirtualKeyCode: character.toUpperCase().charCodeAt(0),
        modifiers: upper ? 8 : 0,
      };
      if (upper)
        await command("Input.dispatchKeyEvent", {
          type: "rawKeyDown",
          key: "Shift",
          code: "ShiftLeft",
          windowsVirtualKeyCode: 16,
          modifiers: 8,
        });
      await command("Input.dispatchKeyEvent", {
        type: "keyDown",
        text: character,
        ...base,
      });
      await command("Input.dispatchKeyEvent", { type: "keyUp", ...base });
      if (upper)
        await command("Input.dispatchKeyEvent", {
          type: "keyUp",
          key: "Shift",
          code: "ShiftLeft",
          windowsVirtualKeyCode: 16,
        });
    }
    for (const type of ["keyDown", "keyUp"])
      await command("Input.dispatchKeyEvent", {
        type,
        key: "Enter",
        code: "Enter",
        windowsVirtualKeyCode: 13,
        ...(type === "keyDown" ? { text: "\r" } : {}),
      });
    mark("password submitted");
    // The desktop: either the same view now labelled Desktop (one connection, ADR 0068) or the desktop view.
    let path = "";
    await until(
      "the desktop",
      async () => {
        path = await evaluate(`(() => {
        const live = document.querySelector('.live-view:not(.signin-view)[data-state="viewing"]');
        if (live) return "desktop view (second connection)";
        const label = document.querySelector('.signin-view .viewer-identity-text span');
        return label && label.textContent === "Desktop" ? "same view (one connection)" : "";
      })()`);
        return Boolean(path);
      },
      150,
    );
    mark(`desktop shown: ${path}`);
  };
  if (!unlocked) await signIn();
  // Reaching the desktop is not enough: the picture must keep coming. Hold the session and count decoded frames.
  const frames = () =>
    evaluate(
      `(() => { const v = document.querySelector('.live-view video'); return v ? v.getVideoPlaybackQuality().totalVideoFrames : -1; })()`,
    );
  const before = await frames();
  await pause(15_000);
  const after = await frames();
  const still = await evaluate(
    `!document.body.innerText.includes("Session ended") && !document.body.innerText.includes("connection ended")`,
  );
  mark(
    `held 15 s: ${after - before} new frames${still ? "" : ", but the view says it ended"}`,
  );
  if (after - before < 60 || !still)
    throw new Error("The desktop picture did not stay live");
  // The pointer drawn by the viewer itself (no round trip): its CSS cursor is the computer's pointer image. Windows
  // hides the pointer until the mouse moves (touch laptops), so move it over the picture first.
  const middle = await evaluate(
    `(() => { const r = document.querySelector(".live-view video").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`,
  );
  for (let step = 0; step < 8; step++) {
    await command("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x: middle.x + step * 6,
      y: middle.y + step * 4,
    });
    await pause(80);
  }
  // The computer sends the shape with its next captured frame: allow a few seconds.
  let pointer = "";
  for (let wait = 0; wait < 30 && pointer !== "drawn here"; wait++) {
    await pause(200);
    pointer = await evaluate(
      `(() => { const c = document.querySelector(".live-view video")?.style.cursor ?? ""; return c.startsWith("url(") ? "drawn here" : c || "not set"; })()`,
    );
  }
  const said = await evaluate(
    `document.querySelector(".live-view video")?.dataset.pointer ?? "no message"`,
  );
  mark(`pointer: ${pointer} (last message: ${said})`);
  if (process.argv.includes("--latency")) {
    // Keystroke to picture: a key pressed in the viewer, through the laptop's input, capture, encoder, the network and
    // this browser's decoder, until the shown picture changes. Notepad with a full page of text makes each keystroke
    // change most of the screen at once (Ctrl+A highlights it all; Right clears it), so a blinking caret or the clock
    // cannot count as the change.
    const text = join(tmpdir(), "beacon-latency.txt");
    await writeFile(
      text,
      Array.from({ length: 60 }, () => "WWWW ".repeat(30)).join("\r\n"),
    );
    // --fast-target: a window that flips black/white within one frame of a key press (scripts/lab/latency-target.ps1),
    // so the number is Beacon's path, not how long Notepad takes to redraw.
    if (process.argv.includes("--fast-target")) {
      const target = `${process.env.LAB_REMOTE_ROOT}/latency-target.ps1`;
      await lab(
        "put",
        join(dirname(fileURLToPath(import.meta.url)), "latency-target.ps1"),
        target,
      );
      await lab(
        "launch",
        "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
        "-NoProfile",
        "-WindowStyle",
        "Hidden",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        target,
      );
    } else {
      const remote = `${process.env.LAB_REMOTE_ROOT}/beacon-latency.txt`;
      await lab("put", text, remote);
      await lab("launch", "C:/Windows/System32/notepad.exe", remote);
    }
    await pause(3000);
    let front = "";
    for (
      let attempt = 0;
      attempt < 6 && !front.includes("beacon-latency");
      attempt++
    ) {
      // Windows will not hand the foreground over on request alone; the helper's focus-checked click on the middle
      // of the named Notepad window does (it refuses a click outside that window).
      const note = JSON.parse((await lab("windows")).stdout).windows.find((w) =>
        String(w.title).includes("beacon-latency"),
      );
      if (note)
        await lab(
          "click",
          String(note.left + Math.round(note.width / 2)),
          String(note.top + Math.round(note.height / 2)),
          "--window",
          "beacon-latency",
        ).catch(() => {});
      await pause(1000);
      front = (await lab("foreground")).stdout;
    }
    if (!front.includes("beacon-latency"))
      throw new Error(
        `Notepad is not in front on the laptop, so keystrokes would go elsewhere (front: ${front.replace(/\s+/g, " ").trim()})`,
      );
    await evaluate(`(() => {
      const v = document.querySelector(".live-view video");
      const c = document.createElement("canvas");
      c.width = 128; c.height = 72;
      const g = c.getContext("2d", { willReadFrequently: true });
      const grab = () => { g.drawImage(v, 0, 0, 128, 72); return g.getImageData(0, 0, 128, 72).data; };
      window.__latency = { result: null }; window.__threshold = ${Number(process.env.LAB_LATENCY_THRESHOLD ?? 400)};
      window.__arm = () => {
        window.__latency.result = null;
        const base = grab();
        let t0 = 0;
        addEventListener("keydown", () => { t0 = performance.now(); }, { capture: true, once: true });
        const step = (now, meta) => {
          if (!t0) { v.requestVideoFrameCallback(step); return; }
          const d = grab();
          let changed = 0;
          for (let i = 0; i < d.length; i += 4)
            if (Math.abs(d[i] - base[i]) + Math.abs(d[i + 1] - base[i + 1]) + Math.abs(d[i + 2] - base[i + 2]) > 90) changed++;
          // arrived: the frame's last packet reached the browser; shown: the frame's expected time on screen.
          if (changed >= window.__threshold) { const direct = window.__beaconDirectTimes?.get(Math.round((meta.mediaTime ?? -1) * 1e6)); window.__latency.result = { ms: now - t0, changed, arrived: meta.receiveTime ? meta.receiveTime - t0 : null, shown: meta.expectedDisplayTime ? meta.expectedDisplayTime - t0 : null, received: direct ? direct.received - t0 : null, decoded: direct?.decoded ? direct.decoded - t0 : null }; }
          else if (performance.now() - t0 > 2000) window.__latency.result = { ms: -1, changed };
          else v.requestVideoFrameCallback(step);
        };
        v.requestVideoFrameCallback(step);
        return true;
      };
      return true;
    })()`);
    const key = async (keyName, code, keyCode, ctrl) => {
      if (ctrl)
        await command("Input.dispatchKeyEvent", {
          type: "rawKeyDown",
          key: "Control",
          code: "ControlLeft",
          windowsVirtualKeyCode: 17,
          modifiers: 2,
        });
      await command("Input.dispatchKeyEvent", {
        type: "rawKeyDown",
        key: keyName,
        code,
        windowsVirtualKeyCode: keyCode,
        modifiers: ctrl ? 2 : 0,
      });
      await command("Input.dispatchKeyEvent", {
        type: "keyUp",
        key: keyName,
        code,
        windowsVirtualKeyCode: keyCode,
        modifiers: ctrl ? 2 : 0,
      });
      if (ctrl)
        await command("Input.dispatchKeyEvent", {
          type: "keyUp",
          key: "Control",
          code: "ControlLeft",
          windowsVirtualKeyCode: 17,
        });
    };
    const samples = [];
    // Keystroke to the frame's arrival (input there, the computer's part, the picture back), and arrival to screen.
    const arrivals = [];
    const viewerParts = [];
    const directParts = { received: [], decode: [], show: [] };
    let missed = 0;
    let lastMiss = null;
    for (let trial = 0; trial < 30; trial++) {
      await evaluate(`window.__arm()`);
      if (trial % 2 === 0) await key("a", "KeyA", 65, true);
      else await key("ArrowRight", "ArrowRight", 39, false);
      let outcome = null;
      for (let wait = 0; wait < 50 && !outcome; wait++) {
        await pause(50);
        outcome = await evaluate(`window.__latency.result`);
      }
      if (outcome && outcome.ms >= 0) {
        samples.push(outcome.ms);
        if (outcome.arrived !== null) arrivals.push(outcome.arrived);
        if (outcome.arrived !== null && outcome.shown !== null)
          viewerParts.push(outcome.shown - outcome.arrived);
        // The direct path: when the frame reached this page, when it was decoded, and when it was on screen.
        if (outcome.received !== null && outcome.decoded !== null) {
          directParts.received.push(outcome.received);
          directParts.decode.push(outcome.decoded - outcome.received);
          directParts.show.push(outcome.ms - outcome.decoded);
        }
      } else {
        missed++;
        lastMiss = outcome;
      }
      await pause(300 + Math.round(Math.random() * 200));
    }
    samples.sort((a, b) => a - b);
    const at = (q) =>
      samples[Math.min(samples.length - 1, Math.floor(q * samples.length))];
    if (samples.length < 20)
      throw new Error(
        `Only ${samples.length} of 30 keystrokes changed the picture (last miss: ${JSON.stringify(lastMiss)}; focus: ${await evaluate(`document.activeElement?.tagName + " " + document.hasFocus()`)})`,
      );
    mark(
      `latency: keystroke to picture median ${at(0.5).toFixed(0)} ms, p90 ${at(0.9).toFixed(0)} ms, min ${samples[0].toFixed(0)} ms (${samples.length} of 30, ${missed} missed)`,
    );
    const stats = await evaluate(`(async () => {
      const peer = (window.__peers || []).find((p) => p.connectionState === "connected");
      if (!peer) return null;
      const report = await peer.getStats();
      let rtt = null, video = null, route = null;
      report.forEach((s) => {
        if (s.type === "candidate-pair" && s.nominated && s.state === "succeeded") {
          rtt = s.currentRoundTripTime;
          const local = report.get(s.localCandidateId), remote = report.get(s.remoteCandidateId);
          route = (local?.candidateType ?? "?") + "/" + (local?.protocol ?? "?") + " to " + (remote?.candidateType ?? "?") + " " + (remote?.address ?? "");
        }
        if (s.type === "inbound-rtp" && s.kind === "video") video = s;
      });
      const offered = [];
      report.forEach((s) => {
        if (s.type === "remote-candidate" || s.type === "local-candidate")
          offered.push((s.type === "remote-candidate" ? "laptop " : "viewer ") + s.candidateType + " " + (s.address ?? "?") + ":" + s.port + "/" + s.protocol);
      });
      report.forEach((s) => {
        if (s.type === "candidate-pair") {
          const local = report.get(s.localCandidateId), remote = report.get(s.remoteCandidateId);
          offered.push("pair " + (local?.candidateType ?? "?") + " to " + (remote?.candidateType ?? "?") + " " + (remote?.address ?? "") + " " + s.state + (s.nominated ? " nominated" : ""));
        }
      });
      window.__offered = offered;
      if (!video) return { rtt, route };
      return {
        rtt,
        route,
        fps: video.framesPerSecond,
        jitterBufferMs: video.jitterBufferEmittedCount ? (1000 * video.jitterBufferDelay) / video.jitterBufferEmittedCount : null,
        decodeMs: video.framesDecoded ? (1000 * video.totalDecodeTime) / video.framesDecoded : null,
        processingMs: video.framesDecoded && video.totalProcessingDelay !== undefined ? (1000 * video.totalProcessingDelay) / video.framesDecoded : null,
        assemblyMs: video.framesAssembledFromMultiplePackets ? (1000 * video.totalAssemblyTime) / video.framesAssembledFromMultiplePackets : null,
        decoder: video.decoderImplementation,
        peers: window.__peers.length,
        dropped: video.framesDropped,
        size: video.frameWidth + "x" + video.frameHeight,
        // Which path the picture took: the direct one (a generated track, ADR 0071) or the video track.
        path: (() => { const track = document.querySelector(".live-view video")?.srcObject?.getVideoTracks?.()[0]; return track ? (track.constructor.name === "MediaStreamTrackGenerator" ? "direct" : "video track") : "?"; })(),
      };
    })()`);
    const direct = await evaluate(
      `JSON.stringify(window.__beaconDirectVideo ?? null)`,
    );
    if (direct !== "null") console.log(`        direct video: ${direct}`);
    const median = (list) =>
      list.length
        ? [...list].sort((a, b) => a - b)[Math.floor(list.length / 2)]
        : null;
    if (directParts.received.length)
      mark(
        `latency: direct path: keystroke to frame received ${median(directParts.received).toFixed(0)} ms, received to decoded ${median(directParts.decode).toFixed(0)} ms, decoded to on screen ${median(directParts.show).toFixed(0)} ms (medians of ${directParts.received.length})`,
      );
    // The input channel's own round trip (ADR 0071 ping), next to the network's.
    const inputRtt = JSON.parse(
      await evaluate(`JSON.stringify(window.__beaconInputRtt ?? [])`),
    );
    if (inputRtt.length)
      mark(
        `latency: input channel round trip median ${median(inputRtt).toFixed(0)} ms (${inputRtt.length} pings)`,
      );
    const arrivedMs = median(arrivals);
    const viewerMs = median(viewerParts);
    if (arrivedMs !== null)
      mark(
        `latency: keystroke to frame arrival median ${arrivedMs.toFixed(0)} ms; ${stats?.rtt ? `minus the round trip, the computer's part ~${(arrivedMs - stats.rtt * 1000).toFixed(0)} ms; ` : ""}arrival to screen median ${viewerMs === null ? "?" : viewerMs.toFixed(0)} ms (the laptop's log has "input to frame sent")`,
      );
    if (stats)
      mark(
        `latency: ${stats.path ?? "?"} path; route ${stats.route ?? "?"}; network round trip ${stats.rtt === null ? "?" : (stats.rtt * 1000).toFixed(0)} ms,${stats.fps ?? "?"} fps at ${stats.size ?? "?"}, jitter buffer ${stats.jitterBufferMs?.toFixed(0) ?? "?"} ms, receive-to-decoded ${stats.processingMs?.toFixed(0) ?? "?"} ms, decode ${stats.decodeMs?.toFixed(1) ?? "?"} ms (${stats.decoder ?? "?"}), ${stats.dropped ?? 0} dropped`,
      );
    else
      mark(
        `latency: no connection statistics (${await evaluate(`String((window.__peers || []).length) + " peers"`)})`,
      );
    console.log(
      `        candidates: ${(await evaluate(`(window.__offered || []).join("; ")`)) || "none"}`,
    );
    console.log(
      `        added from the laptop: ${(await evaluate(`(window.__added || []).join("; ")`)) || "none"}`,
    );
    await lab("close", "beacon-latency").catch(() => {});
  }
  if (process.argv.includes("--input")) {
    // Input fidelity (R24) over the one connection: physical keys (US layout, with Shift) and the text path (the
    // viewer's keyboard field: accents, symbols and other scripts) typed into an empty Notepad file, saved with Ctrl+S
    // through the viewer, then read back from the laptop and compared.
    const name = "beacon-input.txt";
    const local = join(tmpdir(), name);
    await writeFile(local, "");
    const remote = `${process.env.LAB_REMOTE_ROOT}/${name}`;
    await lab("put", local, remote);
    // LAB_INPUT_TARGET=box: a plain Windows text box (scripts/lab/input-box.ps1) instead of Notepad, to tell our
    // injection apart from an editor's own text handling.
    const box = process.env.LAB_INPUT_TARGET === "box";
    if (box) {
      const script = `${process.env.LAB_REMOTE_ROOT}/input-box.ps1`;
      await lab(
        "put",
        join(dirname(fileURLToPath(import.meta.url)), "input-box.ps1"),
        script,
      );
      await lab(
        "launch",
        "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        script,
        "-Path",
        remote,
      );
    } else await lab("launch", "C:/Windows/System32/notepad.exe", remote);
    await pause(box ? 5000 : 3000);
    let front = "";
    for (
      let attempt = 0;
      attempt < 6 && !front.includes("beacon-input");
      attempt++
    ) {
      const note = JSON.parse((await lab("windows")).stdout).windows.find((w) =>
        String(w.title).includes("beacon-input"),
      );
      if (note)
        await lab(
          "click",
          String(note.left + Math.round(note.width / 2)),
          String(note.top + Math.round(note.height / 2)),
          "--window",
          "beacon-input",
        ).catch(() => {});
      await pause(1000);
      front = (await lab("foreground")).stdout;
    }
    if (!front.includes("beacon-input"))
      throw new Error("The input test file is not in front on the laptop");
    await evaluate(`document.querySelector(".live-view video").focus(), true`);
    // US layout: each character's key and whether Shift is held.
    const keys = {};
    const row = (plain, shifted, codes) =>
      [...plain].forEach((c, i) => {
        keys[c] = { code: codes[i], shift: false };
        keys[shifted[i]] = { code: codes[i], shift: true };
      });
    row("`1234567890-=", "~!@#$%^&*()_+", [
      "Backquote",
      "Digit1",
      "Digit2",
      "Digit3",
      "Digit4",
      "Digit5",
      "Digit6",
      "Digit7",
      "Digit8",
      "Digit9",
      "Digit0",
      "Minus",
      "Equal",
    ]);
    row("[]\\;',./", '{}|:"<>?', [
      "BracketLeft",
      "BracketRight",
      "Backslash",
      "Semicolon",
      "Quote",
      "Comma",
      "Period",
      "Slash",
    ]);
    for (const c of "abcdefghijklmnopqrstuvwxyz") {
      keys[c] = { code: `Key${c.toUpperCase()}`, shift: false };
      keys[c.toUpperCase()] = { code: `Key${c.toUpperCase()}`, shift: true };
    }
    keys[" "] = { code: "Space", shift: false };
    const press = async (code, key, modifiers = 0) => {
      for (const type of ["rawKeyDown", "keyUp"])
        await command("Input.dispatchKeyEvent", { type, code, key, modifiers });
    };
    const withShift = async (shift, run) => {
      if (shift)
        await command("Input.dispatchKeyEvent", {
          type: "rawKeyDown",
          code: "ShiftLeft",
          key: "Shift",
          modifiers: 8,
        });
      await run();
      if (shift)
        await command("Input.dispatchKeyEvent", {
          type: "keyUp",
          code: "ShiftLeft",
          key: "Shift",
        });
    };
    const physical =
      "The Quick Brown Fox 1234567890 ~!@#$%^&*()_+ `-=[]\\;',./ {}|:\"<>?";
    for (const c of physical) {
      const k = keys[c];
      await withShift(k.shift, () => press(k.code, c, k.shift ? 8 : 0));
      await pause(15);
    }
    await press("Enter", "Enter");
    // The text path: the viewer's keyboard field sends committed text as text, not keys.
    const text = process.env.LAB_INPUT_TEXT ?? "café naïve – €5 ü ß 日本語 😀";
    await evaluate(
      `document.querySelector(".live-view video").dispatchEvent(new Event("beacon-keyboard")), true`,
    );
    await pause(300);
    await command("Input.insertText", { text });
    await pause(800);
    await evaluate(`document.querySelector(".live-view video").focus(), true`);
    await pause(200);
    // Save: Ctrl+S through the viewer (the text box saves by itself).
    if (!box)
      await command("Input.dispatchKeyEvent", {
        type: "rawKeyDown",
        code: "ControlLeft",
        key: "Control",
        modifiers: 2,
      });
    if (!box) await press("KeyS", "s", 2);
    if (!box)
      await command("Input.dispatchKeyEvent", {
        type: "keyUp",
        code: "ControlLeft",
        key: "Control",
      });
    await pause(2000);
    const back = join(tmpdir(), `back-${name}`);
    await lab("get", remote, back);
    const saved = (await readFile(back, "utf8"))
      .replace(/^\uFEFF/, "")
      .split(/\r?\n/);
    const report = (label, wanted, got) => {
      if (got === wanted) return `${label} exact`;
      const at = [...wanted].findIndex((c, i) => [...(got ?? "")][i] !== c);
      return `${label} DIFFERS at ${at} (wanted ${JSON.stringify([...wanted].slice(at, at + 6).join(""))}, got ${JSON.stringify([...(got ?? "")].slice(at, at + 6).join(""))})`;
    };
    const physicalResult = report("physical keys", physical, saved[0]);
    const textResult = report("text path", text, saved[1]);
    mark(`input: ${physicalResult}; ${textResult}`);
    if (textResult.includes("DIFFERS"))
      console.log(`        text arrived as ${JSON.stringify(saved[1])}`);
    await lab("close", "beacon-input").catch(() => {});
    if (physicalResult.includes("DIFFERS") || textResult.includes("DIFFERS"))
      throw new Error("Typed text did not arrive exactly");
  }
  if (process.argv.includes("--file")) {
    // Stage 2 (ADR 0068): a file sent over the same connection lands in the owner's Downloads\Beacon Remote.
    const name = `beacon-e2e-${Date.now()}.txt`;
    const local = join(tmpdir(), name);
    await writeFile(local, `Beacon Remote lab file ${name}\n`);
    await until(
      "Send file",
      () =>
        evaluate(
          `[...document.querySelectorAll("button")].some((b) => b.textContent.trim() === "Send file")`,
        ),
      30,
    );
    const { result: documentNode } = await command("DOM.getDocument", {});
    const { result: found } = await command("DOM.querySelector", {
      nodeId: documentNode.root.nodeId,
      selector: '.signin-view input[type="file"]',
    });
    await command("DOM.setFileInputFiles", {
      files: [local],
      nodeId: found.nodeId,
    });
    await until(
      `"Sent ${name}"`,
      () =>
        evaluate(
          `document.body.innerText.includes(${JSON.stringify(`Sent ${name}`)})`,
        ),
      60,
    );
    mark(`file sent: ${name}`);
    const landed = await exec(
      "ssh",
      [
        host,
        `powershell -NoProfile -Command "Test-Path 'C:\\Users\\BeaconTest\\Downloads\\Beacon Remote\\${name}'"`,
      ],
      { windowsHide: true },
    ).catch(() => ({ stdout: "" }));
    if (!landed.stdout.includes("True"))
      throw new Error("The file did not arrive in the owner's Downloads");
    mark("file arrived in the owner's Downloads\\Beacon Remote");
  }
  if (process.argv.includes("--devices")) {
    const folder = process.env.LAB_REMOTE_ROOT;
    // Runs PowerShell in the test account's own session, where its drives and cameras are, and returns the output.
    const look = async (script) => {
      const out = `${folder}/look-${Date.now()}.txt`;
      const wrapped = `$ProgressPreference='SilentlyContinue'; $o = try { & { ${script} } *>&1 | Out-String } catch { "$_" }; [IO.File]::WriteAllText('${out}.part', $o); Move-Item '${out}.part' '${out}'`;
      // As a file: the lab helper does not take a command line this long.
      const sent = join(tmpdir(), `beacon-look-${Date.now()}.ps1`);
      await writeFile(sent, `\uFEFF${wrapped}`);
      await lab("put", sent, `${out}.ps1`);
      await rm(sent);
      await lab(
        "launch",
        "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
        "-NoProfile",
        "-WindowStyle",
        "Hidden",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        `${out}.ps1`,
      );
      const { stdout } = await exec(
        "ssh",
        [
          host,
          `powershell -NoProfile -Command "$e=(Get-Date).AddSeconds(60); while(-not (Test-Path '${out}') -and (Get-Date) -lt $e){Start-Sleep -Milliseconds 200}; [Convert]::ToBase64String([IO.File]::ReadAllBytes('${out}')); Remove-Item '${out}','${out}.ps1'"`,
        ],
        { windowsHide: true },
      );
      return Buffer.from(stdout.trim(), "base64").toString("utf8");
    };
    let cameraTool;
    if (process.env.LAB_CAMERA_TOOL) {
      cameraTool = `${folder}/see_camera.exe`;
      await lab("put", process.env.LAB_CAMERA_TOOL, cameraTool);
    }
    await checkDevices({
      evaluate,
      until,
      pause,
      mark,
      look,
      cameraTool,
      signIn,
      lock: () =>
        lab(
          "launch",
          "C:/Windows/System32/rundll32.exe",
          "user32.dll,LockWorkStation",
        ),
    });
  }
  if (process.argv.includes("--drive")) {
    // Stage 2 (ADR 0068): the shared folder over the same connection. A person at the laptop clicks Allow and picks a
    // folder in the window Windows opens; the viewer then lists it.
    const button = (label) =>
      `[...document.querySelectorAll(".signin-view button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)})`;
    const said = () =>
      evaluate(
        `[...document.querySelectorAll(".viewer-status")].map((p) => p.textContent.trim()).filter(Boolean).join(" | ")`,
      ).catch(() => "");
    await until(
      "Shared folder",
      () => evaluate(`Boolean(${button("Shared folder")})`),
      30,
    );
    await evaluate(`(${button("Shared folder")}.click(), true)`);
    // With the owner's one-time setup the folder opens at once; without it the owner is asked.
    let listed = false;
    await until(
      "the shared folder or the owner's approval prompt",
      async () => {
        listed = await evaluate(
          `Boolean(document.querySelector(".signin-drive"))`,
        );
        return (
          listed ||
          (await evaluate(
            `document.body.innerText.includes("Waiting for approval on the device")`,
          ))
        );
      },
      20,
    ).catch(async (error) => {
      throw new Error(
        `${error.message} (viewer said: ${(await said()) || "nothing"})`,
      );
    });
    if (listed) {
      const count = await evaluate(
        `document.querySelectorAll(".signin-drive li").length`,
      );
      mark(
        `drive: the shared folder opened at once (${count} entries; the owner's one-time setup)`,
      );
    }
  }
  if (
    process.argv.includes("--drive") &&
    !(await evaluate(`Boolean(document.querySelector(".signin-drive"))`))
  ) {
    const button = (label) =>
      `[...document.querySelectorAll(".signin-view button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)})`;
    const said = () =>
      evaluate(
        `[...document.querySelectorAll(".viewer-status")].map((p) => p.textContent.trim()).filter(Boolean).join(" | ")`,
      ).catch(() => "");
    mark("drive: the owner's computer is asking for approval");
    console.log(
      "        waiting up to 30 s for Allow, then up to 60 s for a folder to be picked…",
    );
    await until(
      "Allow on the laptop",
      () =>
        evaluate(`document.body.innerText.includes("Approved on the device")`),
      32,
    );
    mark("drive: approved on the laptop");
    // The folder picker opens after Allow; until a folder is chosen the computer answers "no-folder".
    await until(
      "the shared folder to be listed",
      async () => {
        await evaluate(
          `(${button("Shared folder")}?.getAttribute("aria-expanded") === "true" || ${button("Shared folder")}?.click(), true)`,
        );
        await new Promise((resolve) => setTimeout(resolve, 1500));
        return evaluate(`Boolean(document.querySelector(".signin-drive"))`);
      },
      60,
    ).catch(async (error) => {
      throw new Error(
        `${error.message} (viewer said: ${(await said()) || "nothing"})`,
      );
    });
    const count = await evaluate(
      `document.querySelectorAll(".signin-drive li").length`,
    );
    mark(`drive: the shared folder is listed (${count} entries)`);
    // One Allow is enough: asking again while the owner chose the folder would have put a second prompt up.
    const finalWords = await said();
    if (finalWords.includes("declined"))
      throw new Error(`A second request was made (viewer said: ${finalWords})`);
  }
  if (process.argv.includes("--privacy")) {
    // Privacy mode: the laptop's own screen goes dark (a panel excluded from capture) while the viewer still sees the
    // desktop. Checked from both sides, then turned off again.
    const button = (label) =>
      `[...document.querySelectorAll(".signin-view button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)})`;
    const brightness = () =>
      evaluate(`(() => {
        const v = document.querySelector(".live-view video");
        const c = document.createElement("canvas");
        c.width = 64; c.height = 36;
        const g = c.getContext("2d");
        g.drawImage(v, 0, 0, 64, 36);
        const d = g.getImageData(0, 0, 64, 36).data;
        let sum = 0;
        for (let i = 0; i < d.length; i += 4) sum += d[i] + d[i + 1] + d[i + 2];
        return sum / (d.length / 4) / 3;
      })()`);
    await until("Privacy", () => evaluate(`Boolean(${button("Privacy")})`), 30);
    await evaluate(`(${button("Privacy")}.click(), true)`);
    await until(
      "the privacy panel on the laptop",
      async () =>
        (await lab("windows")).stdout.includes("Beacon Remote privacy"),
      15,
    );
    await pause(1500);
    const seen = await brightness();
    mark(
      `privacy: the laptop's screen is covered; the viewer still sees the desktop (brightness ${seen.toFixed(0)} of 255)`,
    );
    if (seen < 25)
      throw new Error("The viewer sees a dark screen: the panel was captured");
    const shotAt = process.argv.indexOf("--privacy-shot");
    if (shotAt > 0)
      await lab(
        "shot",
        "--scale",
        "0.4",
        "--out",
        process.argv[shotAt + 1],
      ).catch(() => {});
    // LAB_PRIVACY_HOLD=seconds keeps it on so a person at the laptop can look and try the keyboard and mouse.
    const hold = Number(process.env.LAB_PRIVACY_HOLD ?? 0);
    if (hold > 0) {
      console.log(`        privacy stays on for ${hold} s…`);
      await pause(hold * 1000);
    }
    await evaluate(`(${button("Privacy on")}.click(), true)`);
    await until(
      "the privacy panel to close",
      async () =>
        !(await lab("windows")).stdout.includes("Beacon Remote privacy"),
      15,
    );
    mark("privacy: turned off; the laptop's screen is back");
  }
  // Closes this test's elevated windows ("BeaconUAC") through the view: the lab helper cannot touch an elevated
  // window, but the view's keyboard (the SYSTEM worker) can. Each is brought forward, then `exit` is typed into it.
  const closeElevated = async () => {
    for (let attempt = 0; attempt < 8; attempt++) {
      if (!(await lab("windows")).stdout.includes("BeaconUAC")) return true;
      await lab("raise", "BeaconUAC").catch(() => {});
      await pause(600);
      await evaluate(
        `document.querySelector(".live-view video")?.focus(), true`,
      );
      for (const letter of "exit") {
        const upper = letter.toUpperCase();
        for (const type of ["keyDown", "keyUp"])
          await command("Input.dispatchKeyEvent", {
            type,
            key: letter,
            code: `Key${upper}`,
            windowsVirtualKeyCode: upper.charCodeAt(0),
            ...(type === "keyDown" ? { text: letter } : {}),
          });
      }
      for (const type of ["keyDown", "keyUp"])
        await command("Input.dispatchKeyEvent", {
          type,
          key: "Enter",
          code: "Enter",
          windowsVirtualKeyCode: 13,
          ...(type === "keyDown" ? { text: "\r" } : {}),
        });
      await pause(1200);
    }
    return !(await lab("windows")).stdout.includes("BeaconUAC");
  };
  if (process.argv.includes("--close-uac"))
    mark(
      (await closeElevated())
        ? "cleanup: no elevated test windows left"
        : "cleanup: elevated test windows still open",
    );
  if (process.argv.includes("--uac")) {
    // UAC over the one connection: a program asks to run as administrator, the secure desktop with the prompt shows
    // in the view, and Esc from the viewer declines it. (The test account is not an administrator, so its prompt asks
    // for an administrator's password, which this test never types.)
    const thumbnail = () =>
      evaluate(`(() => {
        const v = document.querySelector(".live-view video");
        const c = document.createElement("canvas");
        c.width = 32; c.height = 18;
        const g = c.getContext("2d");
        g.drawImage(v, 0, 0, 32, 18);
        return [...g.getImageData(0, 0, 32, 18).data];
      })()`);
    // How bright the left edge is. Windows dims the whole screen behind its prompt; a window opening on the desktop
    // (Beacon's own, after a sign-in) changes the picture too, but not that.
    const brightness = (picture) => {
      let sum = 0;
      for (let y = 0; y < 17; y++)
        for (let x = 0; x < 6; x++)
          for (let c = 0; c < 3; c++) sum += picture[(y * 32 + x) * 4 + c];
      return sum / (17 * 6 * 3);
    };
    // A prompt must not cost the connection any of its tools.
    const tools = () =>
      evaluate(
        `[...document.querySelectorAll(".signin-view button")].map((b) => b.textContent.trim()).filter(Boolean).join(", ")`,
      );
    const offered = await tools();
    const desktop = brightness(await thumbnail());
    if (desktop < 20)
      throw new Error("The desktop is too dark to tell when Windows dims it");
    await lab(
      "launch",
      "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
      "-NoProfile",
      "-WindowStyle",
      "Hidden",
      "-Command",
      "Start-Process cmd.exe -ArgumentList '/k title BeaconUAC' -Verb RunAs",
    );
    let dimmed = 1;
    await until(
      "the UAC prompt in the view",
      async () => {
        dimmed = brightness(await thumbnail()) / desktop;
        if (dimmed >= 0.7) return false;
        // A dark window can flash up while the program starts; the prompt stays.
        await pause(2000);
        dimmed = brightness(await thumbnail()) / desktop;
        return dimmed < 0.7;
      },
      40,
    );
    mark(
      `uac: the prompt shows in the view (the screen behind it at ${Math.round(dimmed * 100)}% brightness)`,
    );
    const shotAt = process.argv.indexOf("--uac-shot");
    if (shotAt > 0) {
      const { result } = await command("Page.captureScreenshot", {
        format: "png",
      });
      await writeFile(
        process.argv[shotAt + 1],
        Buffer.from(result.data, "base64"),
      );
    }
    await evaluate(`document.querySelector(".live-view video")?.focus(), true`);
    if (process.argv.includes("--uac-approve")) {
      // A person approves it in this (headed) viewer with their own PIN or password; nothing is typed for them.
      console.log(
        "        >>> Type your PIN in the viewer window's UAC prompt now (waiting up to 3 minutes)…",
      );
      // Only a new elevated window counts (an earlier run's may still be open).
      const count = async () =>
        ((await lab("windows")).stdout.match(/BeaconUAC/g) ?? []).length;
      const before = await count();
      await until(
        "the elevated program after approving",
        async () => (await count()) > before,
        180,
      );
      mark("uac: approved from the viewer; the elevated program is running");
      await pause(1500);
      mark(
        (await closeElevated())
          ? "uac: closed the elevated window through the view"
          : "uac: an elevated window is still open",
      );
    } else {
      for (const type of ["rawKeyDown", "keyUp"])
        await command("Input.dispatchKeyEvent", {
          type,
          key: "Escape",
          code: "Escape",
          windowsVirtualKeyCode: 27,
        });
      await until(
        "the desktop after declining",
        async () => brightness(await thumbnail()) / desktop > 0.9,
        20,
      );
      const { stdout: waiting } = await exec(
        "ssh",
        [
          host,
          `powershell -NoProfile -Command "Start-Sleep 1; @(Get-Process consent -ErrorAction SilentlyContinue).Count"`,
        ],
        { windowsHide: true },
      );
      if (waiting.trim() !== "0")
        throw new Error("The prompt is still open although it was declined");
      const windows = (await lab("windows")).stdout;
      if (windows.includes("BeaconUAC"))
        throw new Error(
          "The elevated program started although the prompt was declined",
        );
      await until(
        "the same tools as before the prompt",
        async () => (await tools()) === offered,
        10,
      );
      mark(`uac: the same tools afterwards (${offered})`);
      mark(
        "uac: declined from the viewer; back on the desktop, nothing elevated started",
      );
    }
  }
  if (process.argv.includes("--wait-end")) {
    // Stays on the owner's desktop until something at the laptop ends the connection (another user signing in,
    // Stop, Disable, sign out); a person does that while this waits. LAB_WAIT_END=seconds (default 300).
    const limit = Number(process.env.LAB_WAIT_END ?? 300);
    console.log(
      `        connected; waiting up to ${limit} s for the laptop to end it…`,
    );
    const started = Date.now();
    await until(
      "the connection to end",
      () =>
        evaluate(
          `[...document.querySelectorAll(".signin-view button")].some((b) => b.textContent.trim() === "Close")`,
        ),
      limit,
    );
    mark(
      `ended from the laptop after ${((Date.now() - started) / 1000).toFixed(1)} s of waiting`,
    );
    // What the person was told (the reason matters as much as the ending). LAB_END_SAYS=text makes it a check.
    const said = await evaluate(
      `document.querySelector(".signin-view")?.innerText.split("\\n").map((l) => l.trim()).filter((l) => /ended|Someone|stopped|expired|unavailable/i.test(l)).join(" | ") ?? ""`,
    );
    mark(`the viewer said: ${said || "(nothing)"}`);
    if (process.env.LAB_END_SAYS && !said.includes(process.env.LAB_END_SAYS))
      throw new Error(
        `Expected the viewer to say "${process.env.LAB_END_SAYS}"`,
      );
  }
  if (process.argv.includes("--sharpness")) {
    // Sharp text on a still screen: how crisp the shown picture is (mean absolute Laplacian of its luminance, higher
    // is sharper) at intervals while nothing changes. A rising value means the encoder refines a still picture by
    // itself; a flat one means it needs a high-quality refresh.
    const sharpness = () =>
      evaluate(`(() => {
        const v = document.querySelector(".signin-view video, .live-view video");
        const c = document.createElement("canvas");
        c.width = v.videoWidth; c.height = v.videoHeight;
        const g = c.getContext("2d", { willReadFrequently: true });
        g.drawImage(v, 0, 0);
        const { data, width, height } = g.getImageData(0, 0, c.width, c.height);
        const y = (i) => 0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2];
        let sum = 0, n = 0;
        for (let row = 1; row < height - 1; row += 2)
          for (let col = 1; col < width - 1; col += 2) {
            const i = (row * width + col) * 4;
            sum += Math.abs(4 * y(i) - y(i - 4) - y(i + 4) - y(i - width * 4) - y(i + width * 4));
            n++;
          }
        return sum / n;
      })()`);
    // A big change first: open Start (Ctrl+Esc) through the viewer, then close it, and measure the screen settling.
    const centre = await evaluate(
      `(() => { const r = document.querySelector(".signin-view video, .live-view video").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`,
    );
    for (const type of ["mousePressed", "mouseReleased"])
      await command("Input.dispatchMouseEvent", {
        type,
        x: centre.x,
        y: centre.y,
        button: "left",
        clickCount: 1,
      });
    const escape = async (ctrl) => {
      if (ctrl)
        await command("Input.dispatchKeyEvent", {
          type: "rawKeyDown",
          key: "Control",
          code: "ControlLeft",
          windowsVirtualKeyCode: 17,
          modifiers: 2,
        });
      for (const type of ["rawKeyDown", "keyUp"])
        await command("Input.dispatchKeyEvent", {
          type,
          key: "Escape",
          code: "Escape",
          windowsVirtualKeyCode: 27,
          modifiers: ctrl ? 2 : 0,
        });
      if (ctrl)
        await command("Input.dispatchKeyEvent", {
          type: "keyUp",
          key: "Control",
          code: "ControlLeft",
          windowsVirtualKeyCode: 17,
        });
    };
    await escape(true);
    await pause(1500);
    await escape(false);
    const samples = [];
    for (const at of [0.2, 0.5, 1, 2, 4, 8]) {
      await pause(
        (at - (samples.length ? samples[samples.length - 1][0] : 0)) * 1000,
      );
      samples.push([at, await sharpness()]);
    }
    mark(
      `sharpness while still at ${await evaluate(`(() => { const v = document.querySelector(".signin-view video, .live-view video"); return v.videoWidth + "x" + v.videoHeight; })()`)}: ${samples.map(([at, value]) => `${at} s ${value.toFixed(2)}`).join(", ")}`,
    );
  }
  if (process.argv.includes("--monitors")) {
    // Several monitors (ADR 0068): the toolbar names the shown monitor; each click shows the next. Checked by the
    // button's words and by the picture changing, then back to the first. Needs a second monitor on the laptop.
    const monitorButton = `[...document.querySelectorAll(".signin-view button")].find((b) => /^(Monitor \\d+ of \\d+|All \\d+ monitors)$/.test(b.textContent.trim()))`;
    const words = () => evaluate(`${monitorButton}?.textContent.trim() ?? ""`);
    const thumbnail = () =>
      evaluate(`(() => {
        const v = document.querySelector(".live-view video");
        const c = document.createElement("canvas");
        c.width = 32; c.height = 18;
        const g = c.getContext("2d");
        g.drawImage(v, 0, 0, 32, 18);
        return [...g.getImageData(0, 0, 32, 18).data];
      })()`);
    const difference = (a, b) =>
      a.reduce((sum, value, i) => sum + Math.abs(value - b[i]), 0) / a.length;
    await until(
      "the monitor button",
      async () => Boolean(await words()),
      20,
    ).catch(() => {
      throw new Error("No monitor button: the laptop reports one monitor");
    });
    const count = Number((await words()).split(" of ")[1]);
    mark(
      `monitors: the laptop has ${count}; the viewer shows "${await words()}"`,
    );
    let before = await thumbnail();
    // Each monitor in turn, then (a computer that offers it) every monitor at once, then back to the first.
    let sawAll = false;
    for (let next = 2; next <= count + 2; next++) {
      const index =
        next > count ? (sawAll || next > count + 1 ? 1 : "all") : next;
      if (next === count + 2 && !sawAll) break;
      await evaluate(`(${monitorButton}.click(), true)`);
      if (index === "all") {
        // An older computer goes straight back to the first monitor.
        await until(
          "all monitors or the first",
          async () =>
            [`All ${count} monitors`, `Monitor 1 of ${count}`].includes(
              await words(),
            ),
          15,
        );
        if ((await words()) === `Monitor 1 of ${count}`) {
          mark("monitors: this computer does not offer all at once");
          break;
        }
        sawAll = true;
      } else
        await until(
          `monitor ${index}`,
          async () => (await words()) === `Monitor ${index} of ${count}`,
          15,
        );
      await pause(1500);
      const after = await thumbnail();
      const changed = difference(before, after);
      mark(
        `monitors: showing ${index} of ${count} (picture changed by ${changed.toFixed(1)})`,
      );
      if (changed < 2)
        throw new Error(`The picture did not change for monitor ${index}`);
      const shotAt = process.argv.indexOf("--monitors-shot");
      if (shotAt > 0) {
        const { result } = await command("Page.captureScreenshot", {
          format: "png",
        });
        await writeFile(
          process.argv[shotAt + 1].replace(/\.png$/, `-${index}.png`),
          Buffer.from(result.data, "base64"),
        );
      }
      const hold = Number(process.env.LAB_MONITOR_HOLD ?? 0);
      if (hold > 0 && index !== 1) {
        console.log(`        monitor ${index} stays shown for ${hold} s…`);
        await pause(hold * 1000);
      }
      before = after;
    }
  }
  if (process.argv.includes("--print")) {
    // Stage 2 (ADR 0068): printing over the same connection. A person at the laptop clicks Allow and chooses a
    // printer in the dialog Windows opens; the viewer then sends a small text file to it.
    const button = (label) =>
      `[...document.querySelectorAll(".signin-view button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)})`;
    const said = () =>
      evaluate(
        `[...document.querySelectorAll(".viewer-status")].map((p) => p.textContent.trim()).filter(Boolean).join(" | ")`,
      ).catch(() => "");
    await until("Print", () => evaluate(`Boolean(${button("Print")})`), 30);
    await evaluate(`(${button("Print")}.click(), true)`);
    await until(
      "the owner's approval prompt",
      () =>
        evaluate(
          `document.body.innerText.includes("Waiting for approval on the device")`,
        ),
      20,
    ).catch(async (error) => {
      throw new Error(
        `${error.message} (viewer said: ${(await said()) || "nothing"})`,
      );
    });
    mark("print: the owner's computer is asking for approval");
    console.log(
      "        waiting up to 30 s for Allow, then up to 60 s for a printer to be chosen…",
    );
    await until(
      "Allow on the laptop",
      () =>
        evaluate(`document.body.innerText.includes("Approved on the device")`),
      32,
    );
    mark("print: approved on the laptop");
    const name = `beacon-print-${Date.now()}.txt`;
    const local = join(tmpdir(), name);
    await writeFile(local, `Beacon Remote lab print ${name}\n`);
    const { result: documentNode } = await command("DOM.getDocument", {});
    // The printer is known once the owner has chosen it: Print then opens the file picker, which this run fills.
    await until(
      "a printer to be chosen",
      async () => {
        await evaluate(`(${button("Print")}.click(), true)`);
        await new Promise((resolve) => setTimeout(resolve, 1500));
        return !(await said()).includes("choosing a printer");
      },
      60,
    );
    const { result: found } = await command("DOM.querySelectorAll", {
      nodeId: documentNode.root.nodeId,
      selector: '.signin-view input[type="file"]',
    });
    // The print picker is the last file input in the rail (the first is Send file).
    await command("DOM.setFileInputFiles", {
      files: [local],
      nodeId: found.nodeIds.at(-1),
    });
    await until(
      "the computer to confirm printing",
      () => evaluate(`document.body.innerText.includes("Printed ${name}")`),
      60,
    ).catch(async (error) => {
      throw new Error(
        `${error.message} (viewer said: ${(await said()) || "nothing"})`,
      );
    });
    mark(`print: the computer printed ${name}`);
  }
  if (process.argv.includes("--clipboard")) {
    // Stage 2 (ADR 0068): a clipboard write over the same connection needs the owner's live approval. The run
    // proves the whole path (viewer, server arbiter, worker, the owner's relay and its approval prompt) by reaching
    // "waiting for approval", then cancels from the viewer; nothing is typed or clicked on the laptop.
    const button = (label) =>
      `[...document.querySelectorAll(".signin-view button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)})`;
    await until(
      "Send clipboard",
      () => evaluate(`Boolean(${button("Send clipboard")})`),
      30,
    );
    // The browser's own clipboard needs a user gesture; a stand-in text is enough here.
    await evaluate(
      `(navigator.clipboard.readText = async () => "Beacon Remote lab clipboard", ${button("Send clipboard")}.click(), true)`,
    );
    // With the owner's one-time setup the clipboard is set at once; without it the owner is asked.
    let direct = false;
    await until(
      "the clipboard to be set or the owner's approval prompt",
      async () => {
        direct = await evaluate(
          `document.body.innerText.includes("Sent your clipboard to the computer.")`,
        );
        return (
          direct ||
          (await evaluate(
            `document.body.innerText.includes("Waiting for approval on the device")`,
          ))
        );
      },
      20,
    ).catch(async (error) => {
      // What the viewer was telling the person instead (status lines only).
      const shown = await evaluate(
        `[...document.querySelectorAll(".viewer-status")].map((p) => p.textContent.trim()).filter(Boolean).join(" | ")`,
      ).catch(() => "");
      throw new Error(`${error.message} (viewer said: ${shown || "nothing"})`);
    });
    if (direct) mark("clipboard: set at once (the owner's one-time setup)");
    else mark("clipboard: the owner's computer is asking for approval");
    if (direct) {
      // Nothing to approve or cancel.
    } else if (process.argv.includes("--approve")) {
      // A person at the laptop allows it in the Beacon Remote window; then the same Send goes through.
      console.log("        waiting up to 30 s for Allow on the laptop…");
      await until(
        "Allow on the laptop",
        () =>
          evaluate(
            `document.body.innerText.includes("Approved on the device")`,
          ),
        32,
      );
      mark("clipboard: approved on the laptop");
      await evaluate(`(${button("Send clipboard")}.click(), true)`);
      await until(
        "the clipboard to be set",
        () =>
          evaluate(
            `document.body.innerText.includes("Sent your clipboard to the computer.")`,
          ),
        10,
      ).catch(async (error) => {
        const shown = await evaluate(
          `[...document.querySelectorAll(".viewer-status")].map((p) => p.textContent.trim()).filter(Boolean).join(" | ")`,
        ).catch(() => "");
        throw new Error(
          `${error.message} (viewer said: ${shown || "nothing"})`,
        );
      });
      mark("clipboard: the owner's computer confirmed it was set");
    } else {
      await until("Cancel", () => evaluate(`Boolean(${button("Cancel")})`), 5);
      await evaluate(`(${button("Cancel")}.click(), true)`);
      await until(
        "the request to be cancelled",
        () =>
          evaluate(`document.body.innerText.includes("Request cancelled.")`),
        10,
      );
      mark("clipboard: request cancelled from the viewer");
    }
  }
  if (process.argv.includes("--relock")) {
    // One connection both ways: locking from the desktop brings the same view back to the lock screen.
    await lab(
      "launch",
      "C:/Windows/System32/rundll32.exe",
      "user32.dll,LockWorkStation",
    );
    mark("locked again from the desktop");
    const beforeLock = await frames();
    await pause(12_000);
    const afterLock = await frames();
    const ended = await evaluate(
      `document.body.innerText.includes("Session ended") || document.body.innerText.includes("connection ended")`,
    );
    mark(
      `after relock: ${afterLock - beforeLock} new frames${ended ? ", view ended" : ""}`,
    );
    if (ended || afterLock - beforeLock < 30)
      throw new Error(
        "The view did not follow the console back to the lock screen",
      );
  }
  const shotAt = process.argv.indexOf("--shot");
  if (shotAt > 0 && process.argv[shotAt + 1]) {
    // The viewer as the person sees it at the end of the run (the page only, never the laptop's own screen).
    const { result: shot } = await command("Page.captureScreenshot", {
      format: "png",
    });
    await writeFile(process.argv[shotAt + 1], Buffer.from(shot.data, "base64"));
    mark(`viewer screenshot saved`);
  }
  result = "pass";
} catch (error) {
  if (error.message !== "boot check complete")
    console.log(`${at().padStart(6)} s  FAILED: ${error.message}`);
  const pageErrors = await viewer
    .evaluate(`(window.__labErrors ?? []).slice(-5).join(" | ")`)
    .catch(() => "");
  if (pageErrors) console.log(`        page errors: ${pageErrors}`);
  const directState = await viewer
    .evaluate(`JSON.stringify(window.__beaconDirectVideo ?? null)`)
    .catch(() => "null");
  if (directState !== "null")
    console.log(`        direct video: ${directState}`);
  const labEnd = await viewer.evaluate(`window.__labEnd ?? ""`).catch(() => "");
  if (labEnd) console.log(`        sign-in connection ended: ${labEnd}`);
  const shown = await viewer
    .evaluate(
      `[...document.querySelectorAll(".error, [role=alert], .viewer-status, .signin-status, .live-view [aria-live]")].map((e) => e.textContent.trim()).filter(Boolean).join(" | ").slice(0, 300)`,
    )
    .catch(() => "");
  if (shown) console.log(`        the page said: ${shown}`);
  // What the viewer was telling the person at that moment (status lines and tool buttons only).
} finally {
  await viewer.close().catch(() => {});
}

// The laptop's own account of the run (states and counts only).
const { stdout } = await exec(
  "ssh",
  [
    host,
    `powershell -NoProfile -Command "Get-Content '${signinLog}' -Tail 60 | Select-String -Pattern 'continuing|handoff|media cleanup|desktop host|draining|authority'"`,
  ],
  { windowsHide: true },
).catch(() => ({ stdout: "(laptop log unavailable)" }));
console.log(
  "\nLaptop log:\n" + stdout.trim().split("\n").slice(-10).join("\n"),
);
if (marks["password submitted"] !== undefined) {
  const shown = Object.entries(marks).find(([name]) =>
    name.startsWith("desktop shown"),
  );
  if (shown)
    console.log(
      `\nPassword to desktop: ${(shown[1] - marks["password submitted"]).toFixed(1)} s; Connect to picture: ${(marks["first picture"] - marks["Connect clicked"]).toFixed(1)} s`,
    );
}
console.log(`Result: ${result}`);
process.exitCode = result === "pass" ? 0 : 1;
