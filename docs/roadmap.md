# Beacon Remote roadmap

Updated December 8, 2026 (handoff refreshed after M4 and pasted files; no lab device was connected). This is the one current plan. The previous, longer version (build logs, the November 27
review table, older milestones) is kept in [history](history/roadmap-2026-11-29-before-cleanup.md); earlier plans are in
[roadmap history](history/roadmap-history.md). Do not copy status from history without checking it.

Source and CI do not prove device, boot, privacy or network acceptance: "checked on the laptop" below means a recorded
lab run (`scripts/lab/e2e.mjs`) on the Surfiena lab laptop, and "owner-checked" means the owner looked at the device.

## Goal

After a one-time setup, the owner's trusted computers are reachable from anywhere with one click and one connection:
from a powered-off or locked computer, through the Windows password prompt, onto the desktop, with the pointer,
keyboard, files, clipboard, printing and monitors behaving as if local, and nothing to approve again.

## Where it stands

| Area                       | State                                                                                                                                                                                                                               |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Production                 | `9261047` (keyframe on request, native resolution, all monitors, first-picture keyframe), with sign-in access and the one connection **on** (owner approved, Nov 29). Downloads: the sign-in build of `9261047` and the Android app |
| One connection (ADR 0068)  | One process for everything: lock screen → password → desktop, unlocked Connect, fresh sign-in and Switch user all stay on one connection (password to desktop 0.6 s; checked Nov 30). No handoff to a second connection             |
| Sign-in screen             | Reachable with nobody signed in, after a restart (3.6 s) and after sign-out; UAC prompts show in the view, can be declined, and approved with the owner's own PIN typed in the viewer (owner-checked)                               |
| Tools, one-time setup      | Files, clipboard (automatic for the owner), shared folder, printing, drop files on the picture: set up once with trusted control, never asked again                                                                                 |
| Privacy and input blocking | Local screen blanked, local keyboard and mouse blocked; Ctrl+Alt+Del ends it (owner-checked)                                                                                                                                        |
| Monitors                   | Switch between monitors, including portrait, and all monitors at once in one picture laid out as Windows arranges them (3 monitors, checked Nov 30)                                                                                 |
| Pointer                    | Drawn by the viewer at the mouse, shape sent from the computer as a small PNG (checked)                                                                                                                                             |
| Picture                    | The owner's desktop at its own resolution (up to 4K) with a graphics-card encoder, the sign-in screen Full HD; small text no longer shrunk away (Nov 30, checked)                                                                   |
| Latency                    | Keystroke to picture 270 ms median on the lab's internet path (native size, Nov 30); Connect to picture 3.1 s; the computer's own part ~36 ms; 60 fps on the desktop                                                                |
| Power                      | Restart from the web; Wake-on-LAN through another device on the network, now including the phone; Wake & connect in one click                                                                                                       |
| Android host               | Pairing, video, touch, typing, unattended connect, files on the Pixel; the lab app's accessibility check blocks control                                                                                                             |
| Security                   | Another user signing in (including Switch user) ends the connection with "Someone else signed in" and nothing reaches their desktop (owner-checked Nov 30); visible notice with Stop on every desktop; leases renewed every 15 s    |

## Handoff for the next agent

Kept current as work lands, so a new session can continue without the chat history.

- **Working copy:** this repository's checkout under `D:/Dev`; for Remote, a scratch worktree has been used
  (`D:/Dev/scratch/br-deploy-note`). Start every change on a new branch from `origin/main`, then PR, wait for the four
  CI checks (control-plane, native, android, security), and merge with `gh pr merge N --merge` (the repository does not
  allow auto-merge; a branch behind `main` must be updated first).
- **Production:** the owner has given standing approval to deploy (November 29). Follow [deployment.md](deployment.md)
  exactly: backup service first, `git archive` the merge commit into a new release folder, rewrite
  `compose.release-images.json` from the current one (keeps `CONSOLE_CONTINUITY_ENABLED`), build, tag
  `rollback-<old>`, stop backend, migrate, verify, up, check `/health` `/ready` and the health dry run, repoint
  `current` and `DEPLOYED_RELEASE`, then add a dated record at the top of deployment.md. Downloads: build with
  `scripts/Build-DevelopmentHost.ps1 -SignInMedia -RequireSigning` (never redirect its output in Windows PowerShell),
  `scripts/publish-download.mjs`, keep the previous manifest as `manifest.json.<old8>`, write the manifest last.
  Publish an installer only after the lab laptop has run it (single-monitor lock → desktop at least).
- **Lab:** `scripts/lab/` (tunnel keeper, `lab-development.ts` test server, `Invoke-LabCycle.ps1`, `e2e.mjs` and its
  flags). The test account is BeaconTest; `e2e.mjs` types its password only when Windows has its tile selected. The
  owner's own account is on the same laptop: never type the owner's PIN or password, and never act in their session.
- **Built December 4–8 (merged, unreleased, each needs a device run; see the testing queue):** clipboard formatting and
  images (#255, #257), larger messages on the sign-in connection (#255, a real bug: >4 KB lane messages stopped the
  relay), real touch (#258), the input ping (#259), pen (#260), relative mouse (#261), one application window (#262)
  the computer's sound (#263), a viewer folder shown as a read-only drive on the computer (#266, M4, ADR 0072)
  and sent files landing on the computer's clipboard (#267, M2); security updates for `serde_json` (RUSTSEC-2026-0649/0650/0659), `serde` and
  `pin-project-lite` (yanked). Every new capability is advertised by the computer in its display message first, so
  an older viewer never sees it; the website must still go out before installers that add display fields.
- **In flight (December 1, end of session):** nothing half-done in code. **Production is still `9261047`.** Merged to
  `main` but **not released** (website, server or installer):
  - **Security pins** in `pnpm-workspace.yaml`: `ws` 8.23.0 (GHSA-37g9-w4hg-h9qr, memory exhaustion through
    automatic pongs; it reaches the live server's WebSocket signaling through `@fastify/websocket`, so production is
    exposed until the next deploy) and `cross-spawn` 7.1.2 (GHSA-ghv9-86vm-4v8m, MCP tool only). `ws` 8.23.1 is
    deliberately not used: its stricter `Sec-WebSocket-Version` parsing made four backend WebSocket tests get 400.
    **Deploy policy (owner, December 1 evening):** get every roadmap item working first, then deploy everything
    together. The `ws` exposure on the live server is accepted until then; the standing approval to deploy stands for
    that final release.
  - **Latency work (ADR 0071, M1):** the direct video path in the viewer (`apps/web/src/direct-video.ts`, wired in
    `signin-connection.ts`; Chrome and Edge only, off with `localStorage` `beacon-direct-video=off`); capture waits for
    the next frame (`signin_capture.rs`, `FRAME_WAIT_MS`); colour conversion on the graphics card
    (`apps/windows-agent/src/signin_gpu.rs`); the threaded processor conversion (`apps/windows-session/src/pixels.rs`,
    tested bit-identical to the old one); the send loop serving frames first; per-step latency traces. None of these
    add protocol fields, so website and installer can go out in either order (otherwise: website first).
  - Earlier and still unreleased: stage 4a (`broker_wire.rs`, unused) and the Android update/network change (needs a
    Pixel run, then a new APK; see the testing queue).
  - Lab laptop: three monitors attached (an SSH session reports one screen; ask the viewer, `--monitors`). BeaconTest is
    signed in and runs the latest `main` agent. The helper tasks under the owner's account (`BeaconLabAgent`,
    `BeaconLabAgent-watch`) existed before December 1 and were only re-registered unchanged by a mistaken
    `lab.mjs install`. This session's tunnel keeper and lab test server were stopped at its end: start them again as
    described under Lab.
  - Build output: `dist/` holds about 320 lab installers from the iterations (ignored by git); keep the newest per
    commit if space is needed, and never delete without looking.
- **Codex review (R01–R36, November 27):** checked December 1 against the archived table in
  [history](history/roadmap-2026-11-29-before-cleanup.md): every item is fixed in code. Four still need a device or
  configuration check, not code: R04 (recovery window, verified in source only), R24 (input acceptance matrix written;
  device runs open), R32 (per-monitor DPI in the host window; check on a mixed-DPI setup) and R35 (TCP/TLS relay for
  browsers built; needs a relay configured).
- **For the design pass and audit (Codex, from December 1):** the owner asked for a full design pass, frontend polish
  and an audit next (plan item M9). Start from [design/DIRECTION.md](../design/DIRECTION.md) and the screens in
  `apps/web/src` (`SignInView.tsx` is the live viewer, `LiveView.tsx` the older attended viewer), the Windows host
  window (`apps/windows-host`), the Android app and the installer. Code most worth a second pair of eyes, newest first:
  `signin_gpu.rs` (unsafe D3D11 video processor code, the COM reference held in `D3D11_VIDEO_PROCESSOR_STREAM`, the
  mapped NV12 read), the capture wait in `signin_capture.rs` (a blocking `AcquireNextFrame` delays a stop by up to
  8 ms), `direct-video.ts` (encoded streams are requested at peer creation; once requested, frames flow only while
  the pipe runs), and the peer loop's arm order in `signin_media.rs` (frames before housekeeping; a steady frame
  stream must not starve the authority checks). Keep the boundaries in "Working boundaries" below.
- **Lab measurements:** `e2e.mjs --timeline` (Connect to picture, step by step), `--latency` (keystroke to picture,
  with the computer's and the viewer's steps; add `--fast-target` to type into a window that redraws at once instead of
  Notepad, and `--no-direct` to compare the browser's own video path),
  `--sharpness` (crispness of a still screen over 8 s), `--monitors` (each monitor, then all).
- **Android builds:** `apps/android-host`, run `sh ./gradlew --no-daemon :app:testDebugUnitTest :app:lintDebug` through
  Git Bash with `JAVA_HOME` = Android Studio's `jbr` folder (not its `bin`) and `ANDROID_HOME` = the user's
  `AppData\Local\Android\Sdk`.
- **CI:** `files_transport::pause_oversize_garbage_and_cancel_leave_nothing` failed once on a Windows runner (a deleted
  file still listed); it now allows Windows a moment. If a native check fails on code a PR did not touch, read the log
  and re-run the failed job (`gh run rerun <id> --failed`) before changing anything.
- **Docs (December 1):** dated and superseded pages were moved to [history](history/README.md); the current set is this
  roadmap, [deployment.md](deployment.md), [testing-remaining.md](testing-remaining.md), the
  [parity plan](rdp-vnc-parity-roadmap.md) and the decision records. The pairing-code record is now ADR 0070 (it
  shared 0068 with the one connection).
- **Reboots:** the owner allows rebooting the lab laptop whenever a test needs it (December 1). After a restart:
  `e2e.mjs --boot` only checks the sign-in screen; `--from-signin` signs BeaconTest in (typed only when its tile is
  selected); then start its helper with `ssh beacon-surfiena-link schtasks /Run /TN BeaconLabAgent-BeaconTest` (the
  logon task did not start it). Never run `lab.mjs install` over that SSH account: it registers the helper for the
  owner's account, not BeaconTest's.
- **Lab browser:** the lab viewer uses installed Chrome with its own empty profile (Playwright's Chromium has no H.264
  for WebCodecs). The lab session is minted when `lab-development.ts` starts; the doctor says when it has expired.
- **Version skew:** the viewer's display schema is strict, so a computer that sends a field the deployed website does
  not know ends every connection. Release the website before installers that add fields.
- **Start of the next session (state on December 4):**
  - **Power and lab:** both machines were shut down on December 1 (19:09). Power the lab laptop on; after Windows starts,
    run `node scripts/lab/doctor.mjs`, `e2e.mjs --boot` (sign-in screen reachable), `e2e.mjs --from-signin` (signs
    BeaconTest in; typed only when its tile is selected), then
    `ssh beacon-surfiena-link schtasks /Run /TN BeaconLabAgent-BeaconTest`. Start the tunnel keeper
    (`node scripts/lab/tunnel.mjs keep`) and the lab test server (`lab-development.ts` with
    `LAB_SCHEMA=lab_dev_934cb4410046418bae7b8e3d64932e9d`) as background jobs. The laptop runs the latest `main` agent.
  - **Open Dependabot PRs:** #226 (`ws` 8.23.1) is superseded on purpose: `pnpm-workspace.yaml` pins `ws` 8.23.0
    because 8.23.1 failed four backend WebSocket tests; close it with that note, or take it only with a test fix.
    #222 (`zip` 9.8), #223 (`zeroize`), #224 (TypeScript 6), #225 (`bytes`), #227 (`@types/node`): check each
    with the four CI checks; TypeScript 6 is a major version and may need code changes.
  - **Work, in order** (nothing is deployed until all of it works):
    1. M1 latency: run the input ping in the lab (built, #259) to split the 35–40 ms still unaccounted for, the
       same-network measurement (Chrome 158 hides local addresses behind mDNS names; try
       an enterprise policy or a camera grant in the lab's own Chrome profile), then intra refresh and the 16 ms pause
       after each frame.
    2. M9 design pass and audit (Codex), against design/DIRECTION.md.
    3. M2 clipboard: built (formatting, images, and files sent from the viewer land on the computer's clipboard to
       paste in Explorer); device runs. Files copied on the computer to the viewer remain (browsers cannot put
       files on the viewer's clipboard; a download is the way).
    4. M3 input fidelity: built (touch, pen, relative mouse; keys and Keyboard Lock were in place); device runs.
    5. M4 drive mapping: done, read-write (#280), and it passed on the lab VM, also through a lock and an unlock
       (ADR 0072).
    6. M5 sound: built (#263), needs a listening run. M6 webcam (Windows 11 virtual camera); microphone, USB, smart
       card and serial wait for the owner's driver-signing decision.
    7. M7: one application window is built (#262); several desktops at once only on Windows Server or Linux.
    8. M8 stage 4b, the network broker behind a flag, then the review (4c) and default on (4d).
    9. M10 Android screen-off, and the device runs in the testing queue (including R04, R24, R32 and R35 from the
       Codex review).
    10. Then one release: website and server, then installers and the Android app, per [deployment.md](deployment.md).

## Testing queue

Built and unit-tested, waiting for a device run. Each line says what to run and what passing looks like; record the
result in [testing-remaining.md](history/testing-ledger-2026-11-30.md) and move the item up into "Where it stands".

| What                              | Needs                                      | Run and expect                                                                                                                                                                                                                                                                                                                                                                                                       |
| --------------------------------- | ------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Cold boot, automatic sign-in      | The lab laptop (reboots allowed, Dec 1)    | `shutdown /g` with BeaconTest signed in; Connect reaches its desktop on one connection                                                                                                                                                                                                                                                                                                                               |
| Pixel wakes the laptop            | The new phone build installed on the Pixel | Laptop asleep; Wake from the phone; the laptop answers Connect                                                                                                                                                                                                                                                                                                                                                       |
| Android update and network        | The Pixel with this build                  | Update the app while available: it is available again without opening it. Switch Wi-Fi off and on: available again within seconds                                                                                                                                                                                                                                                                                    |
| Picture stays on the card         | A real computer with a graphics card       | Create `picture-on-card` (ADR 0071) and connect: the log says "picture stays on it", the picture is right through lock, UAC and a monitor switch, and `--latency` is lower than without the file                                                                                                                                                                                                                     |
| Small frames twice                | The lab VM, then a real computer           | `--cable --latency --fast-target` before and after (ADR 0071): the agent log says "small frames also go on their own lane", the viewer's `copiesFirst` is close to `copies`, keystroke to picture is about 10 ms lower, and the picture stays right through lock, UAC and a few % of lost packets                                                                                                                    |
| Keyframe on request               | A lossy link (e.g. clumsy on the lab PC)   | Drop a few % of packets during `--latency`: the laptop log shows `keyframe sent on the viewer's request` and the picture recovers at once                                                                                                                                                                                                                                                                            |
| Clipboard formatting, large lanes | The lab laptop                             | Copy formatted text (Word or a web page) and a screenshot on each side: both paste on the other (the image in Paint and in a browser); copy 10 KB of text from the laptop and send a 1 MB file over the one connection: both arrive and the connection stays up                                                                                                                                                      |
| Viewer folder as a drive          | The lab laptop and Chrome                  | Share folder, pick a folder with a large video and a document: a drive letter appears on the computer; open both (the video starts before it has all arrived); changing, deleting or renaming a file there is refused (read-only); check whether a new file can be saved there (Cloud Files cannot refuse it; it would stay on the computer only until sharing ends); Stop sharing: the drive and its files are gone |
| Sound                             | The lab laptop and headphones              | Sound on, play a video on the owner's desktop: it is heard in the viewer, in step with the picture; Sound off, pause or Stop: silence at once                                                                                                                                                                                                                                                                        |
| One window                        | The lab laptop                             | Windows, pick Notepad: only Notepad is shown and clicks land in it; move and resize it: the picture follows; minimise it: the whole screen comes back                                                                                                                                                                                                                                                                |
| Relative mouse                    | The lab laptop                             | Lock mouse, then look around in a 3D program or game: the view turns with the mouse without the pointer hitting the screen edge; Esc frees it                                                                                                                                                                                                                                                                        |
| Pen                               | A tablet or 2-in-1 with a stylus           | Draw in a paint program on the owner's desktop: pressure changes the line, the eraser end erases, the barrel button right-clicks, hovering shows the pen cursor; Stop leaves nothing pressed                                                                                                                                                                                                                         |
| Real touch                        | A touch-screen viewer (phone or tablet)    | Direct touch mode on the owner's desktop: tap, drag, two-finger pinch in a photo viewer and scroll in a browser behave as touch on Windows; lifting all fingers or Stop leaves nothing pressed                                                                                                                                                                                                                       |
| Physical checks                   | The owner at the laptop                    | Audio by ear, a wired Wake-on-LAN machine, a screen reader                                                                                                                                                                                                                                                                                                                                                           |

## Plan (December 1, 2026)

The owner's bar (December 1): keystroke to picture about 25 ms, never more than 50 ms of our own; every gap to RDP, VNC
and the remote-desktop apps closed so that Beacon is better, then a full design pass. Where each area stands against
the others, and why each plan makes Beacon better rather than level, is in
[rdp-vnc-parity-roadmap.md](rdp-vnc-parity-roadmap.md).

Each milestone is coded and unit-tested first; the device runs are collected in the testing queue and run in batches so
coding keeps moving. Each ends with a PR, the four CI checks, merge, and a production rollout where it changes
something shipped (an installer only after a lab run). Work in this order:

**M1. Latency** ([ADR 0071](decisions/0071-latency-budget-and-direct-video.md)). Target 25 ms on the same network, the
network round trip + 20 ms over the internet. Now (Dec 1, lab internet path, 40–60 ms round trip): keystroke to
picture **229 ms** median, p90 340 ms (from 304/670 ms) typing into Notepad; **143 ms**, best 92 ms, against a window
that repaints at once (`--fast-target`), so ~85 ms of the Notepad number is Notepad redrawing.

1. Done: every latency run reports the path, the round trip, which video path was used, and the computer's own steps
   (press to captured, captured to encoded, encoded to sent).
2. Done: the direct video path in Chrome and Edge (encoded frames from the receiver, decoded with WebCodecs, no jitter
   buffer); the ordinary track is the fallback. Not yet released.
3. Done: colour conversion on the graphics card for the owner's desktop (processor conversion threaded otherwise),
   capture waits for Windows' next frame, a finished frame is sent before housekeeping. The computer's part is 34 ms;
   the viewer's 7 ms (decode 1, to screen 6); fast-target keystroke to picture 127 ms median on a 45 ms round trip.
   The input ping is built (December 8): the computer offers `latencyPing`, the viewer times the input channel every
   2 s, and `e2e.mjs --latency` prints its round trip next to the network's; the next lab run splits the ~35–40 ms
   still unaccounted for. Built December 24, not yet in the lab: keyframes only when asked instead of every second
   (192 KB each at Full HD), no pause after a lone frame. Next: capture to encoder without leaving the graphics card.
   Done December 24: the worker asked Windows who is on the console about 760 times a second at 2 ms each, two whole
   processors on the lab VM, and input and frames waited behind it. A "yes" now stands for 10 ms while the active
   console, the input desktop and the lease are still checked every time. One run before and one after on the VM
   (four processors, software encoder, 2 ms network): keystroke to picture 173 to 76 ms, input round trip 73 to 3 ms.
4. Done: the ~100 ms that looked unexplained was mostly Notepad's own redraw (see ADR 0071). The
   same network path is measured in the lab VM since December 24; earlier `--cable` numbers took the internet.
5. Direct path first: every local IPv4 address is offered, and since December 24 the browser's hidden address is looked
   up through Windows. Open: IPv6 (needs STUN over IPv6), router port mapping (owner's network only, with a setting).
   Built December 25, not yet in the lab: small frames also go on a data channel, because Chrome holds every received
   video frame for its next 64 Hz tick (about 10 ms less at the median in a Chrome benchmark). The website must be
   deployed before an installer that offers it: an older page ends the connection on the new display field.
6. Display: 120 Hz when the viewer's screen has it.
7. Relay near both ends: needs the owner's choice (Cloudflare TURN or own regions; a cost).
8. Also: Connect to picture (3.1 s). Built December 24, not yet in the lab: the encoder opens while the viewer connects
   (0.25–0.63 s to open, measured locally). Next: send the lease with the wake.

**M2. Clipboard formats.** Built December 4 (unit-tested, needs a device run): formatted text. Windows' "HTML Format"
is read and written beside the text in both directions and in Automatic mode (up to 24 KB of formatting; larger
formatting is left out and the text still goes; older viewers and computers ignore the extra field). Also fixed: the
sign-in connection carried data-channel messages of at most 4096 bytes, so a larger clipboard, file or print
message failed and stopped the relay; it now allows Chrome's 256 KiB. Images (December 8): a copied picture
moves as PNG in both directions and in Automatic mode, up to 1.5 MB; Windows gets "PNG" and a 32-bit CF_DIBV5
(decoded by Windows Imaging Component) so programs that know only bitmaps paste it too; both sides advertise
images first, so older versions never see them. Sent files (December 8): files sent from the viewer go on the computer's clipboard as `CF_HDROP` (#267). Windows reads and writes HTML, RTF, images (`CF_DIBV5`/PNG) and files (`CF_HDROP`, through
the files channel), in both directions, under the existing modes and local approval (ADR 0060); the browser side
through the async clipboard API and paste events.

**M3. Input fidelity.** Built December 8 (unit-tested, needs a touch-screen device run): real touch. With direct
touch on a computer that offers it (`touch` in its display message), each finger on the viewer is a finger on the
computer, through Windows' synthetic touch device (up to 10, every finger in every frame, lifted on release and
across a desktop switch). Already in place: physical keys by scan code (so AltGr and dead keys follow the
computer's layout) and Keyboard Lock in full screen. Pen (December 8): a stylus on the viewer is a Windows pen with
pressure (0–1024), tilt, hover, the barrel button and the eraser, on a computer that offers `pen`; lifted and taken
out of range on release. Relative mouse (December 8): "Lock mouse" holds the pointer in the picture (Pointer Lock,
raw movement) and sends how far it moved, for games and 3D programs, on a computer that offers `relativeMouse`; Esc
frees it. Physical keys (`code` to scan code) so the remote layout, AltGr and dead keys behave as local;
Keyboard Lock in full screen for Alt+Tab, the Windows key and Ctrl+W; Pointer Lock with raw movement; pen with
pressure and multi-touch through `InjectSyntheticPointerInput`; fractional wheel. Checked against the
[input matrix](input-acceptance-matrix.md).

**M4. Drive mapping.** Built December 8, read-only (unit-tested, needs a lab run): Share folder on the viewer
(Chrome and Edge) shows that folder on the computer as a drive letter through Windows Cloud Files, files fetched only
when opened, removed when sharing stops. Design: [ADR 0072](decisions/0072-viewer-folder-as-a-drive.md). Until #271
no file on the drive opened (callbacks had no path). Read-write is built on `feat/folder-write` (December 22, both
sides; a local Cloud Files test and viewer unit tests, no lab or browser run): "Allow changes" under Share folder,
offered when the computer advertises `shareFolderWrite`, asks the browser for read-write; saves, deletes, renames in
one folder and new folders then reach the viewer. Next: a lab run with Chrome or Edge, then merge. The original plan: A folder picked on the viewer's computer appears as a drive letter on the remote computer:
Windows Cloud Files on the remote side (no driver, contents fetched on demand over the files channel), the browser's
File System Access API on the viewer's side (Chrome and Edge). Needs its own decision record first.

**M5. Sound.** Built December 8 (unit-tested, needs a listening run): on the owner's desktop a Sound button turns
the computer's sound on; the worker opens a `beacon-sound-v1` channel (unordered, no retransmits) as a seventh relay
lane, the owner's session program captures the speakers by loopback as 20 ms Opus (ADR 0044) while the lane is open,
not paused and not muted, and the viewer decodes it with WebCodecs and plays it about 60 ms behind, skipping ahead
rather than playing late. Fixed December 23: sound, and a shared folder, could be turned on only once per connection,
and turning sound off could end the other tools. Still open: the viewer's microphone (needs a signed driver). The owner's trusted connections get the computer's sound (on by default, with a switch), Opus at 20 ms
frames, in sync with the picture, following the default device. The viewer's microphone on Windows waits for driver
signing (owner decision below).

**M6. Devices.** Webcam first: the viewer's camera appears on the remote computer as a Windows 11 virtual camera
(`MFCreateVirtualCamera`, no driver), with its own consent and Stop. Design proposed December 22:
[ADR 0073](decisions/0073-viewer-camera-as-a-virtual-camera.md) (a frame-source DLL in Windows' camera service fed
through shared memory; three points to verify on Windows 11 before the build). Microphone, USB, smart card and serial are
designed with the driver-signing decision.

**M7. Independent sessions and applications.** Built December 8 (unit-tested, needs a device run): one
application window. On the owner's desktop, "Windows" lists the owner's application windows (titles only, at most
40); choosing one brings it to the front and shows only it, cropped from its monitor and following it as it moves, with
the pointer mapped into it; "Whole screen" goes back. A window that closes or is minimised falls back to the whole
monitor. Stream a single application window (RemoteApp-style, any Windows
edition); reattach after a drop gets a test; several desktops at once only on Windows Server with Remote Desktop
licences (ADR 0051) or on the Linux host, never by patching Windows.

**M8. Stage 4, privilege split** ([ADR 0069](decisions/0069-signin-network-broker.md)). 4a, the pipe protocol
(`apps/windows-agent/src/broker_wire.rs`), is built. 4b, the sandboxed launch
(`broker_sandbox.rs`, December 23) and the broker process with the worker's side (`broker.rs`, `broker_link.rs`,
December 24), is built behind the off-by-default `network-broker` feature and locally tested (see ADR 0069's status).
Locked and restarted sign-in to the desktop runs with it on the lab VM since December 24. Still open in 4b: lab runs of
the other paths with the broker (`Build-DevelopmentHost.ps1 -SignInMedia -NetworkBroker`). 4c: the review
(handle and token walk-through, refusal tests, an external reviewer's sign-off). 4d: default on, the in-process path
removed. 4d needs the review; nothing makes the broker the default before it.

**M9. Design pass.** Every screen, state and message on the website, the viewer, the Windows app, the Android app and
the installer, against [design/DIRECTION.md](../design/DIRECTION.md): one inventory of screens and states (empty,
loading, error, offline, locked, other user), then a consistent pass on layout, type, spacing, motion, copy,
accessibility (keyboard, screen reader, zoom, contrast) and touch; screenshots before and after in `design/screenshots/`.
Starts once M1–M3 have changed the viewer, so it is polished once.

**M10. Android.** Built Nov 30 and waiting for the Pixel: availability after an app update and after a network change.
Built December 24, waiting for the Pixel: fast sharing no longer reads pictures back from the graphics chip for a
diagnostic that is off; without fast sharing, screenshots run at 2.9 a second instead of 2.4–2.5 (emulator; Android
allows 3).
Then what the viewer sees while the phone's screen is off, and the background limits.

## Later stages

In this order; each needs its own decision record first.

1. **Release readiness:** a publicly trusted code-signing certificate (or MSIX/Store) so installs need no trust script;
   automatic updates by default with rollback; one guided first-run setup with ready/not-ready checks; the
   independent security review of the SYSTEM worker, the relay and the server.
2. **Native viewer** for Windows and macOS (the end state for 25 ms, every shortcut), with H.265/AV1 and 4:4:4 text.
3. **Reach:** macOS and Linux hosts ([ADR 0066](decisions/0066-hosting-beyond-windows-and-android.md); Linux brings
   separate desktops per user), an iPhone/iPad viewer, a one-step self-hosted server and relay.
4. **Beyond one owner:** teams, roles, access requests and audit export
   ([ADR 0065](decisions/0065-organization-roles-policy-and-audit.md)); passkeys and single sign-on; support links with
   hand-over between technicians.
5. **Agent control:** scoped, revocable access for an AI agent (pointer, keyboard, UI tree, files) with receipts and
   an instant Stop ([ADR 0064](decisions/0064-semantic-ui-targets-for-agents.md)); Motive integration.

## Needs the owner

- **A relay near both ends** (M1 step 6): Cloudflare TURN (paid beyond its free allowance) or own relays in the
  owner's regions.
- **Driver signing** (M5, M6): an EV code-signing certificate and a Microsoft Partner Center account, for the viewer's
  microphone, USB, smart cards and serial ports.
- **Windows Server with Remote Desktop licences**, only if several simultaneous desktops on one Windows computer are
  wanted (M7).
- **A publicly trusted code-signing certificate** (later stage 1).

## Decisions already made

- The one continuous connection is on in production (owner, Nov 29); production deploys follow
  [deployment.md](deployment.md) (backup first, rollback tags, health checks) under the owner's standing approval.
- With trusted control, the owner's tools (files, clipboard, shared folder, printing) are a one-time setup.
- Services may send Ctrl+Alt+Del (`SoftwareSASGeneration`, services bit only); uninstall restores the previous value.
- Clipboard writing in both directions; automatic for the owner's own trusted connection unless they chose Off.
- A privileged SYSTEM service is approved subject to its own security review; USB and microphone redirection are
  approved, each with its own consent and revocation rules.
- No server media storage, and no terminal or general privileged-command surface.

## Working boundaries

Keep visible sharing, single-controller authority, local revoke, short leases, fresh-policy reconnect and
protected-content handling. Never bypass Windows credentials, secure desktop rules, Android lock/PIN or protected
content, and never type the owner's PIN or password. Keep View on the shared VM, independent databases and dedicated
relay ownership. Read [security.md](security.md), [architecture.md](architecture.md) and [workspace.md](workspace.md)
before implementation.

## Sources of truth

[deployment.md](deployment.md) (what is live) · [testing remaining](history/testing-ledger-2026-11-30.md) (next test units) ·
[RDP/VNC parity plan](rdp-vnc-parity-roadmap.md) · [ADR 0068](decisions/0068-one-continuous-console-connection.md) ·
[sign-in authority](signin-authority.md) · [windows agent](windows-agent.md) · [completion checklist](history/completion-checklist.md)
(evidence) · [roadmap history](history/roadmap-history.md)
