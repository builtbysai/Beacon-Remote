// The viewer's own devices on the computer, for e2e.mjs --devices: sound off and on again, a folder shared, stopped and
// another shared on the same connection, saving into a read-write one, and the camera. Uses the lab browser's private
// storage as the folders and Chrome's test pattern as the camera, so nothing of this computer's is shared or filmed.
//
// `look(script)` runs PowerShell in the test account's own session and returns what it printed.
const OPFS = `
  window.__labFolder = async (name) => (await navigator.storage.getDirectory()).getDirectoryHandle(name, { create: true });
  window.__labWrite = async (folder, file, text) => {
    const handle = await (await __labFolder(folder)).getFileHandle(file, { create: true });
    const out = await handle.createWritable(); await out.write(text); await out.close(); return true;
  };
  window.__labRead = async (folder, file) => {
    try { return await (await (await (await __labFolder(folder)).getFileHandle(file)).getFile()).text(); } catch { return null; }
  };
  window.showDirectoryPicker = () => __labFolder(window.__labPick);
  true`;

export async function checkDevices({
  evaluate,
  until,
  pause,
  mark,
  look,
  cameraTool,
  signIn,
  lock,
}) {
  const button = (label) =>
    `[...document.querySelectorAll(".signin-view button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)})`;
  const has = (label) => evaluate(`Boolean(${button(label)})`);
  const click = (label) => evaluate(`(${button(label)}.click(), true)`);
  const said = () =>
    evaluate(
      `[...document.querySelectorAll(".viewer-status")].map((p) => p.textContent.trim()).filter(Boolean).join(" | ")`,
    );
  const wait = (what, test, seconds = 20) =>
    until(what, test, seconds).catch(async (error) => {
      throw new Error(
        `${error.message} (viewer said: ${(await said().catch(() => "")) || "nothing"})`,
      );
    });

  // LAB_DEVICES=folder, camera or lock runs that part only (lock: not part of the full run).
  const only = process.env.LAB_DEVICES;
  await wait("the Sound button", () => has("Sound off"));
  for (const round of only ? [] : ["on", "on again"]) {
    await click("Sound off");
    await wait(`sound ${round}`, () => has("Sound on"));
    await pause(1500);
    if (!(await has("Sound on")))
      throw new Error(`Sound ${round} did not last`);
    await click("Sound on");
    await wait("sound off", () => has("Sound off"));
    await pause(500);
  }
  if (!only) mark("sound: on, off, on again and off");

  await evaluate(OPFS);
  const share = async (folder, text) => {
    await evaluate(
      `__labWrite(${JSON.stringify(folder)}, "hello.txt", ${JSON.stringify(text)})`,
    );
    await evaluate(`(window.__labPick = ${JSON.stringify(folder)}, true)`);
    await click("Share folder");
    let letter;
    await wait(`"${folder}" to be on the computer`, async () => {
      letter = (await said()).match(
        new RegExp(`"${folder}" is on the computer as ([A-Z]):?`),
      )?.[1];
      return Boolean(letter);
    });
    const read = await look(`Get-Content -Raw '${letter}:\\hello.txt'`);
    if (read.trim() !== text)
      throw new Error(`${folder}: the computer read ${JSON.stringify(read)}`);
    return letter;
  };
  const stop = async (letter) => {
    await click("Stop sharing");
    await wait("sharing to stop", () => has("Share folder"));
    await wait(`drive ${letter} to go`, async () =>
      (await look(`Test-Path '${letter}:\\hello.txt'`)).includes("False"),
    );
  };
  if (!only) {
    await stop(await share("first", "from the first folder"));
    mark("folder: the first was read on the computer and went away");
  }

  if (only === "lock") {
    // The computer is locked and unlocked over one connection while a folder is shared: the drive goes and comes back,
    // and the same tools are offered afterwards.
    const tools = () =>
      evaluate(
        `[...document.querySelectorAll(".signin-view button")].map((b) => b.textContent.trim()).filter(Boolean).join(", ")`,
      );
    const letter = await share("kept", "before the lock");
    await pause(1000);
    const before = await tools();
    mark(`folder: shared as ${letter} and read; tools: ${before}`);
    const state = async () =>
      `drive there: ${(await look(`Test-Path '${letter}:\\hello.txt'`)).trim()}; viewer said: ${(await said()) || "nothing"}`;
    await lock();
    await wait("the drive to go while locked", async () =>
      (await said()).includes("while the computer is locked"),
    );
    await evaluate(`__labWrite("kept", "hello.txt", "written while locked")`);
    mark(`folder while locked: ${await state()}; tools: ${await tools()}`);
    await signIn();
    await wait(
      "the drive to come back",
      async () => (await said()).includes("is on the computer as"),
      15,
    );
    mark(`folder after unlocking: ${await state()}`);
    const read = await look(`Get-Content -Raw '${letter}:\\hello.txt'`);
    if (read.trim() !== "written while locked")
      throw new Error(`After unlocking the computer read ${read.trim()}`);
    await wait(
      "the same tools as before",
      async () => (await tools()) === before,
    );
    mark("tools: the same as before the lock");
    await stop(letter);
    mark("folder: sharing stopped");
    return;
  }

  const changes = `document.querySelector('.signin-view input[aria-label="Let the computer change files here"]')`;
  const writable = await evaluate(`Boolean(${changes})`);
  if (writable && only !== "camera")
    await evaluate(`(${changes}.click(), true)`);
  let letter;
  if (only !== "camera") {
    letter = await share("second", "from the second folder");
    mark("folder: a second was shared on the same connection and read");
  }
  if (only === "camera") mark("folder: left out");
  else if (writable) {
    const did = await look(
      `$t = [Diagnostics.Stopwatch]::StartNew(); $step = { param($name, $what) try { & $what; "$name ok $($t.ElapsedMilliseconds) ms" } catch { "$name FAILED $($t.ElapsedMilliseconds) ms: $_" } }; $ErrorActionPreference = 'Stop'; & $step 'save' { [IO.File]::WriteAllText('${letter}:\\hello.txt', 'changed there') }; & $step 'folder' { New-Item -ItemType Directory '${letter}:\\made' | Out-Null }; & $step 'new' { [IO.File]::WriteAllText('${letter}:\\new.txt', 'new there') }; & $step 'rename' { Rename-Item '${letter}:\\new.txt' 'renamed.txt' }; (Get-ChildItem '${letter}:\\' | ForEach-Object { "$($_.Name)=$($_.Length)" }) -join ' '`,
    );
    const saved = (file) =>
      evaluate(`__labRead("second", ${JSON.stringify(file)})`);
    await wait(
      "the computer's changes in the viewer's folder",
      async () =>
        (await saved("hello.txt")) === "changed there" &&
        (await saved("renamed.txt")) === "new there" &&
        (await saved("new.txt")) === null,
      40,
    ).catch(async (error) => {
      const here = {};
      for (const file of ["hello.txt", "renamed.txt", "new.txt"])
        here[file] = await saved(file);
      throw new Error(
        `${error.message}; the computer: ${did.trim().replace(/\s*\n\s*/g, "; ")}; the viewer's folder: ${JSON.stringify(here)}`,
      );
    });
    await look(`Remove-Item '${letter}:\\renamed.txt'`);
    await wait(
      "the deletion in the viewer's folder",
      async () => (await saved("renamed.txt")) === null,
    );
    mark("folder: a save, a new file, a rename and a deletion came back");
  } else mark("folder: read-write is not offered; skipped");
  if (letter) await stop(letter);
  if (only === "folder") return;

  // The camera, as a program on the computer finds and opens it.
  if (!cameraTool || !(await has("Camera off"))) {
    mark("camera: not offered; skipped");
    return;
  }
  const see = async (seconds) =>
    JSON.parse((await look(`& '${cameraTool}' ${seconds}`)).trim());
  const listed = (seen) =>
    seen.cameras.some((name) => name.startsWith("Beacon Remote camera"));
  if (listed(await see(1)))
    throw new Error("The camera is there before it is on");
  // Why a camera ended, as the page saw it (it only tells the person that it is off).
  await evaluate(`(() => {
    const start = performance.now();
    const said = (window.__labCamera = []);
    const say = (text) => said.push(Math.round(performance.now() - start) + " ms " + text);
    const Encoder = window.VideoEncoder;
    window.VideoEncoder = class extends Encoder {
      constructor(init) {
        super({ output: init.output, error: (error) => { say("encoder failed: " + error); init.error(error); } });
        say("encoder made");
      }
    };
    const close = Object.getOwnPropertyDescriptor(RTCDataChannel.prototype, "onclose");
    Object.defineProperty(RTCDataChannel.prototype, "onclose", { ...close, set(handler) {
      if (this.label !== "beacon-camera-v1" || !handler) return close.set.call(this, handler);
      say("channel " + this.readyState);
      close.set.call(this, (event) => { say("channel closed by the computer"); handler(event); });
    } });
    const media = navigator.mediaDevices;
    const ask = media.getUserMedia.bind(media);
    media.getUserMedia = async (wanted) => {
      const stream = await ask(wanted);
      say("camera given");
      for (const track of stream.getVideoTracks()) track.addEventListener("ended", () => say("camera taken away"));
      return stream;
    };
    return true;
  })()`);
  for (const round of ["on", "on again"]) {
    await click("Camera off");
    await wait(`camera ${round}`, () => has("Camera on"));
    let seen;
    // The first look may start before the first picture has crossed.
    await wait(
      "the viewer's picture on the computer",
      async () => {
        seen = await see(4);
        return listed(seen) && seen.contrast > 60;
      },
      60,
    ).catch(async (error) => {
      throw new Error(
        `${error.message}; the page: ${await evaluate(`__labCamera.join(", ")`)}; the computer: ${JSON.stringify(seen)}`,
      );
    });
    mark(
      `camera ${round}: ${(seen.pictures / seen.seconds).toFixed(0)} pictures a second on the computer`,
    );
    await click("Camera on");
    await wait("camera off", () => has("Camera off"));
    await wait("the camera to go", async () => !listed(await see(1)), 30);
  }
  mark("camera: gone from the computer when off");
}
