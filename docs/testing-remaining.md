# Remaining acceptance and completed evidence

Checkpoint: November 17, 2026. Use with the [parity roadmap](rdp-vnc-parity-roadmap.md)
and [next-agent handoff](history/next-agent-handoff.md). This ledger prevents repetition
of completed tests and prevents source-only checks being called acceptance.

November 30 Windows lab checkpoint (one connection, [ADR 0068](decisions/0068-one-continuous-console-connection.md)):
the handoff to a second desktop connection is retired for trusted computers, so the handoff timings below are history.
On the lab laptop, all on one connection: a fresh sign-in from the sign-in screen (first picture 3.1 s), lock →
password → desktop (desktop 0.6 s after the password), an unlocked Connect with a file (arrived in under 1 s), and
Switch user with the owner present (the viewer followed to the sign-in screen, then said "Someone else signed in").
The owner approved a UAC prompt from the viewer with their own PIN. Still open here: a cold boot with automatic
sign-in and lock, the Pixel waking the laptop from sleep, and timing an unlocked Connect with the wake long poll.
`e2e.mjs` refuses to type the test password unless Windows has the test account's tile selected (an idle sign-in
screen falls back to the last signed-in account).

November 28 Windows lab checkpoint. Three locked-console runs reached live desktop control. The two repeats
recorded `signin.handoff.connected` and took 19 and 13 seconds from password submission to live desktop. A real
restart with the tunnel keeper reached sign-in and then the desktop in the same viewer. The startup wait took 80
seconds after password submission and used a fresh trusted-policy grant. In a follow-up desktop session, the viewer
clicked the intended Notepad test file, typed and saved the expected text. See the
[current handoff](handoff-2026-11-27.md) for the installed build, sign-in fallback and remaining device runs.

The same lab also passed lock during a live desktop session. **Open Windows sign-in** brought up the prompt
from the ended viewer. The signed handoff returned live desktop control 17 seconds after password submission.
The long-idle lock picture remains a separate wake failure.

For P0-4 Windows files and recording, request each from a connected view-only
session. Confirm the local prompt names only that scope, defaults to Decline, and
that approval shows the sharing card entry. Verify the viewer enables files only
after approval, delivered bytes match, and Turn off file and recording access stops
an in-flight transfer while control and video continue. Repeat with Decline, cancel,
expiry, Pause and Stop, and confirm a reconnect restores view-only consent.

For P0-4 Windows control on Surfiena, request control from a connected
view-only session. Confirm the local prompt offers only mouse and keyboard,
defaults to Decline, and closes on cancellation, expiry, lock, Pause or Stop.
After approval verify the local indicator reports control, input works on the
test target, and release occurs on channel loss. Verify the original view can
recover without the added control, and a new control request needs consent.

For P0-4 Android incoming files, start a view-only session without files.
Request file transfer while video plays. Confirm the upload control stays
hidden until the phone's Allow files action and the relay confirmation.
Repeat with Decline, Cancel, timeout, lock, Pause and Stop. Check unauthorised
offers are refused and that an approval during one viewer connection cannot
be reused after reconnect. Verify the delivered file hash and receiver
cleanup on interruption. Include a mixed-version viewer and backend check.

For P0-4 Android control, begin a view-only session from an eligible viewer.
Request control with accessibility enabled and confirm ignored input until
local approval and the matching relay confirmation. Check one active input
channel, tap and typing after approval, and immediate input release on Pause
and Stop. Repeat with decline, expiry, lock, accessibility loss, reconnect
and a helper whose original invitation permits viewing only.

For P0-3 Android consent on device, leave the OS capture picker open while the
viewer cancels and requests again. Verify a fresh local prompt is required,
and the old picker or notification cannot approve the replacement. Repeat with
rotation, late notification delivery and Go offline while consent is pending.

For P1-5, use the viewer's **Keyboard** button with a real dead-key layout,
AltGr and an IME. Verify composed text reaches Windows and Android once, Enter
follows the final committed text, and Escape or focus loss cancels unfinished
composition. Check shortcuts separately in the normal video input mode and
verify the mobile soft keyboard still works.

For the Android reconnect gate, test initial negotiation, a temporary network
loss, viewer reload within the original authorization, and reconnect after
Stop or expiry. Confirm screenshots and remote actions wait for the connected
generation and live lease. Verify a delayed callback from the previous peer
cannot resume sharing or restore its control indicator. Interrupt an incoming
file after the last data chunk and before publication, then verify the pending
file is discarded when authority is lost.

For P1-3, exercise a backpressured upload on real devices. Check viewer Cancel,
host Pause, disconnect and an unresponsive send buffer independently. Confirm
the viewer settles promptly on interruption or after the 30-second drain
timeout, that subsequent selected files do not start, and that the receiving
endpoint discards or retains its partial file as appropriate. Verify interrupted
Windows uploads still resume when the receiver retained matching bytes.

Pixel 7a live permission upgrades (November 18, 2026, acceptance backend,
signed build `99d3739`): with Bedtime on, the prompt reaches the ongoing sharing
notification as well as the request channel. Decline reported "declined" in the
viewer. Allow files delivered a 3 MiB file with a matching SHA-256. Allow control
first failed because the phone registered its channel observer after the input
channel was already open, so the screen-size message was never sent and the viewer
stayed view-only; the fix sends it when the channel is already open. After that, a
remote tap opened the Google search box and typed text arrived. Pause from the
ongoing notification moved the viewer to "paused" with control still granted
(three times). While paused, a click dispatched straight onto the viewer's video
element did not change anything on the phone (the viewer's own paused state also
covers the video, so a real mouse click cannot reach it); this does not separate
the viewer's block from the phone's own refusal of input while paused. One run
ended with "Authorization lapsed" about 80 seconds in, right after the phone had
moved from one Wi-Fi network to another; the lease needs a reply within 3 seconds.
A deliberate test confirmed it: turning the phone's Wi-Fi off for 10 seconds
(adb `svc wifi disable`, back on afterwards) ended the phone's session with
"Authorization lapsed", and the viewer stayed on "connecting" for over 40 seconds
and never recovered once Wi-Fi returned, because the phone had stopped sharing and
needs a fresh approval. The viewer's reconnect window is 120 seconds, so it keeps
saying "Reconnecting" instead of saying the device ended sharing. Not yet tested on
the phone: control expiry, lock, accessibility loss, mid-transfer Pause/Stop and
Pause then a fresh offer. Measured on the Pixel through the relay (one sample,
view only): approval to first frame 689 ms, round trip 58 ms, 576x1280 video.

Surfiena Windows host (November 18, 2026, acceptance backend, signed development
package for `03d649a` staged into the existing isolated fixture; you clicked
Start host and Allow once on the laptop): view-only video and Stop passed through
the relay. 406 frames decoded in 15 seconds, 27.6 FPS, 57 ms round trip, 1280x720.
Approval to first frame was 11.8 seconds, which includes the person's response.
The host needed "Start host" to be clicked after the fixture launched it. Input,
printing, the mute button, session listing, monitor changes and the drive folder
picker were not run in this pass. The backend now also ends a session whose host
has gone silent for 15 seconds after it was renewing its lease (it was not
deployed to the acceptance VM); before this, a phone that lost its connection left
the viewer on "Reconnecting" until the reconnect window ran out.

Flow changes and a host bug found on Surfiena (November 18, 2026): the host
goes online by itself when opened on a paired computer (317 ms, no Start click),
the Windows approval window preselects control when the viewer asked for it, the
viewer's computer row has one Connect button that asks for view and control, the
Android approval screen preselects control and Android 14+ asks for the whole
screen only, and the Windows host window shows only the computer, its status and
the main button until More options is chosen. A connection that asks for control
up front now reaches the input channel on Windows (it failed on November 16); the
older control script then stopped only because its own test window was not
clicked. The bug: after any failed heartbeat the host sent the handled-grant
option without waiting, the server rejected that with 400, and the host showed
"Connection interrupted · Retrying" forever even with the network fine (about 12
minutes on Surfiena). The host now always waits when it names a handled grant, and
the backend accepts the option alone so hosts already installed recover; the
acceptance backend with that rule recovered Surfiena without touching the laptop.
Device approval click counts were not measured exactly.

November 19, 2026, Pixel 7a: a 120 MB file sent from the viewer. Tapping Stop on the phone's sharing notification at about 18 percent ended the session ("Sharing stopped"). The viewer reported "Could not send ... The file connection closed." and no partial copy of the file was in Downloads/Beacon Remote. Partial storage outside Downloads was not inspected. Still open on the Pixel: Pause followed by a fresh offer, control expiry, lock and accessibility loss.

November 19, 2026, Pixel 7a, Pause then fresh offer: after Pause from the notification the viewer showed paused with control still granted; Resume from the notification returned it to viewing. A new files request then prompted "Allow this viewer to send files?", was approved, and a 3 MiB test file was sent (viewer reported "Sent"). Hash of the received copy was checked against the fixture on the phone. Still open on the Pixel: control expiry, lock and accessibility loss.

Android P0-3 now checks the dedicated **While sharing** notification channel as
well as the app-wide notification setting. Android unit/lint/build checks passed.
The guarded Android API 36 emulator test removed the channel while app-wide
notifications remained enabled and verified that real screenshot frames stopped.
November 27, 2026, emulator only (API 36, `BeaconRemote_UI_20261115`, started read-only on its own port, unpaired, no other
accessibility service): `ScreenshotAcceptance` passed on the current main build: Android screenshot API, a real WebRTC
source, bounded frame size, pause and resume, availability shutdown, local revocation, sharing-channel loss and lock-screen
shutdown, with no network and no stored pixels. The runner had gone stale: it still required frames of at most 720
pixels while capture now scales up to 1920, so it is now 1920. When a capture conversion fails the app now logs the kind
of failure (never screen content). Not a phone: the physical matrix above is still open.

November 27, 2026, emulator only: the paired Android screens (Device, Access, Privacy) at the system's 200% font scale,
paired against a disposable local stack (state kept in a scratch folder, a throwaway local account, the emulator's
read-only AVD), with Beacon accessibility left off. Every screen scrolled to its end with no clipped control and no overlap.
One defect: switching tabs kept the previous tab's scroll offset, so Access and Privacy opened part-way down. A tab change
now starts at the top and a refresh of the same tab keeps the place (verified on the emulator). The Clipboard row on the
Device tab is crowded at 200% but readable. Not covered: the "..." menu and the sheets behind each row, large display
size, landscape, and a physical phone.

November 27, 2026, emulator only, second pass on the paired Android app (same disposable local stack): the "..." menu and
its Connection details sheet, a very large display size (about 316 dp wide) with 200% font, and landscape with 200% font.
The menu and Connection details read cleanly. The sheet's close mark was sized in sp inside a fixed circle, so at 200% font
it sat low in the circle; it, and the consent screen's decline mark, are now sized in dp (verified for the sheet). The
Device, Access and Privacy tabs stay readable and scroll at the largest size; in landscape at 200% font the fixed header and
navigation leave about 400 px of content, which scrolls but is cramped. The rows on the Device tab open the Access and
Privacy tabs rather than sheets. Not covered: the consent screen itself (it needs a viewer request), the system dialogs,
tablets and a physical phone.

November 27, 2026, emulator only (`BeaconRemote_UI_20261115`, read-only, `scripts/acceptance/android-ui.mjs` with its dummy
loopback API): the Android app in the web workspace's identity (character cast, Atkinson Hyperlegible Next, warm paper and
tint tiles, pill buttons, light and dark). The runner had not followed the November 20 tab redesign (it looked for the
access switch on the Device tab); it now opens the Access tab, and also captures pairing, Device, Access and Privacy in both
themes and Privacy at 200% font, where it checks that each clipboard choice is at least 48 dp, unclipped, not broken
mid-word and reports its checked state, and that the tabs report which one is selected. It also captures the "..."
menu sheet in both themes. The consent screen's last stock Material button is now a pill. Passed. On a physical Pixel 7a
(Android 17) only the side-by-side `.lab` debug copy was installed, next to the untouched release app; its unpaired pairing
screen renders correctly in dark mode. It was not paired (no fixture of this branch was running), so the paired tabs on a
real phone are not covered. Also not covered: TalkBack and keyboard navigation (semantics were added and asserted, not
listened to), sharing/paused states of the Device tile (no viewer in this fixture) and the smooth-video prompt.

The physical acceptance matrix should
exercise both switches independently. With general notifications still enabled,
turn off **While sharing** in Android Settings before an attended request, during
the capture prompt, and during live attended and unattended sharing. Verify
refusal or teardown as applicable, disabled remote input and files, a terminal
backend session, and no continued capture. Restore the channel through Settings
and verify the ended session cannot resume. Use a separate fresh consent request
to verify attended recovery.

## Latest source-only continuation

The owner resumed development after the documentation checkpoint. `be832b2`
fixes delayed clipboard input after release and stale viewer modifiers. `2fd40a3`
also releases paced Enter/Tab when replacing a paste, including a denied clipboard
read. Channel
regressions failed before the fix and passed afterward; the full web suite/build,
workspace typechecking, lint, formatting and frozen install passed. Add delayed
clipboard permission/Escape/Stop and held-Shift focus loss to the next physical
Surfiena unit; this does not close its acceptance row below. No device state was
freshly inspected or changed. `754f585` removes the moderate minimatch advisory
through TypeScript-ESLint 8.73.0; full audit still fails on high picomatch with no
published patch, while production audit is clean. Keep PR #126 draft.

## Completed physical sequences: do not restart from zero

- Surfiena: signed native startup acknowledgement 208 ms; owner confirmed quick
  Online, Start/Stop toggle and no new terminal. Ordinary view-only video, relay,
  browser Stop/backend end/profile cleanup passed. Ordinary Windows input remains open.
- Pixel: readable pairing; same-signer updates preserving pairing; attended video,
  real browser touch/typing, local Pause/Resume/Stop, backend end and capture teardown.
  Initial view-only first frame was 1467 ms after approval; later control 853 ms.
- Pixel: repeated prompt-free owner connections; competing controller refused 409;
  local Disable ended sharing; fresh request required approval and Decline supplied
  no video/control. Paused typing did not change a focused field and frames stayed
  at 141; Resume restored frames and the same typing worked.
- Pixel: real lock ended sharing and removed capture. Owner subsequently unlocked.
  Accessibility removal during sharing ended video/input and removed CaptureService;
  restoring the service did not restore unattended permission. A fresh request was
  presented and declined. No security setting was written to bypass Android consent.
- Rotation: old viewer failed repeatedly. `c22dc2f` fixes a later display message
  being misrouted to the pending clipboard handler. Regression tests failed before
  the fix and passed after it, including coordinate remapping and clipboard refusal.
  Actual Pixel 324x720 -> 720x324 -> 324x720 stayed connected; landscape typing and
  a far-right clear-field tap worked. This used locally built static assets in an
  owned browser against the real isolated backend; VM viewer remains `0bba353`.
- Signed Android `1afcc9e`: permission-revocation status now says access is off,
  replacing the stale earlier enabled notice. Actual repeated revoke/status review
  passed. Same signer SHA256 `003eaaad33a9ba2e20304a5c3a69cc1a26289bb72a9d1000cbcf81ee0357a0f6`.
- Pixel received `beacon-acceptance-20261117-file.txt`, 3,145,728 bytes, through Beacon;
  actual SHA256 matched `80e8d42a5dd2bfe0c29937412b9ba0edf578f1cf89b49fb9e73aaf1dff4e8178`.
  The harmless file remains in Download/Beacon Remote. Do not claim it was deleted.

These are short physical sequences, not sustained performance or complete platform
acceptance. The old private refusal fixture wrongly required `ended` instead of
`denied`; its newer explicit expected-terminal option passed the refusal sequence.
Successful later runs confirmed backend terminal state and owned profile cleanup.

## Next complete test units, in order

| Priority | Unit to finish                                         | Required terminal evidence                                                                                                                                                                                                                                                                                          |
| -------- | ------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Now      | Restore the intended Pixel test setup after revocation | Read real service state; enable only Beacon accessibility through normal Android UI if needed; confirm unattended remains off until deliberately enabled. Do not use UIAutomator on the owner's phone.                                                                                                              |
| P0       | Normal Surfiena control                                | Matching signed fixture, local approval, moving decoded video, typing/pointer/shortcuts, held modifier/mouse release on Stop/Disconnect/expiry, local revoke; no residual capture/input/task/profile.                                                                                                               |
| P0       | Installed Windows unattended lifecycle                 | Explicit admin installation, per-user startup and independent service identities; cold boot/signed-out/locked states; actual supported sign-in worker capture/input, secure attention, unlock-to-desktop handoff, relock/restart/recovery. Test both Home and authorized Pro/reference hardware where applicable.   |
| P0       | Installer/service lifecycle                            | Clean install, repair, upgrade, rollback, crash/reboot recovery, service/binary drift, disable while offline, cancelled admin step, uninstall/forget/re-enroll; no inherited access or relocated runtime identities. Encrypted recovery first where required.                                                       |
| P0       | Android permission matrix                              | Notification denial/revoke, accessibility off/on, cancelled/expired/duplicate OS capture prompts, view-only versus control/files, local offline/Disable, backend revoke/logout/expiry, backgrounding/screen-off, permission loss mid-transfer and app update/restart. Confirm exact scopes and no silent re-enable. |
| P1       | Network/reconnect                                      | Direct and forced relay; different real networks, Wi-Fi/mobile/VPN/proxy/firewall/IPv6; packet loss/flaps, browser reload/close/reopen, process/backend restart, TURN renewal/capacity, no stale generation/controller or resumed revoked lease.                                                                    |
| P1       | Files/clipboard                                        | Windows both directions and stream/resume; Android cancel/refuse/duplicate/storage-full/large-file/interruption/no-permission. Clipboard real apps/formats, Unicode, unavailable clipboard, unsolicited reply rejection; new format/directory/drive features require implementation first.                          |
| P1       | Displays/input                                         | Windows multiple monitors/mixed DPI/rotation/hotplug/headless; Android attended MediaProjection rotation as well as already checked unattended path; physical control across bounds, layouts/IME/dead keys/AltGr/Unicode/touch/pen; new features require source first.                                              |
| P1       | Audio/recording/chat/handoff                           | Audible Windows loopback with separate consent, mute/Pause/Stop/lease/revoke; no microphone without its new capability. Record only with approval, announcements, local file completion; chat/history/operator handoff and single controller.                                                                       |
| P1       | Power and performance                                  | Actual wired-neighbor WoL/firmware/no-neighbor refusal; sleep/resume/restart. Sustained decode/encode/input latency, load/CPU/RAM/bandwidth/GPU fallback and reference RDP/VNC runs; include failure/recovery percentiles.                                                                                          |
| P2       | Public product/ops                                     | Remaining auth/public/viewer routes; real account lifecycle/MFA/export/deletion and email delivery/client rendering; keyboard/screen-reader/200% zoom/narrow/short/DPI/touch; signed public artifacts, rollback, production backup/independent restore, both products' readiness.                                   |
| P2       | Retention/security                                     | Retired identity reconnect/re-enroll, provider/historical-backup retention, scoped agent abuse/replay/isolation, no credentials/pixels/input in logs, dependency/security gates. Rotate/delete temporary account only at full completion.                                                                           |

For each unit: inspect existing evidence; prepare only its owned fixture; exercise
the real action; test refusal/revoke; stop it; verify backend and device teardown;
write the sanitized result immediately. Save failed/blocked evidence too. Finish
that sequence before broadening the run. Commit checkpoints before context is
exhausted; do not launch a large undifferentiated suite without a bounded end state.

## Windows clipboard modes (ADR 0060) - device checks

Built and unit-tested November 26, 2026; none of this has run on a device. Run on Surfiena with a signed-in desktop and
a control session. Record each result, including refusals.

1. **Default is Button only.** Host window, Access tab: Clipboard shows Button only chosen. Copy text on Surfiena; "Copy
   from computer" in the viewer returns it. "Send clipboard to computer" first answers that access is needed and asks the
   person on Surfiena (sharing card: "Allow the viewer to set this computer's clipboard"); Decline leaves it unset; Allow
   once, then send again, and paste into Notepad on Surfiena.
2. **Off.** Choose Off while connected: the viewer's button disables and says clipboard sharing is off; read and write
   are both refused without reconnecting; nothing moves.
3. **Automatic.** Choose Automatic: copy on Surfiena and it appears in the browser clipboard; copy in the browser, return
   to the viewer, and it lands on Surfiena. A copy from a password manager (marks its clip as excluded) is not pushed.
   The viewer's own write is not echoed back.
4. **Limits.** A 9,000-character send is refused in the viewer; a second send within a second is refused; thirty in a
   minute stops further ones.
5. **Pause, Stop and view-only.** Pause: refusals say sharing is paused. A view-only connection has no clipboard button
   effect (the computer says it needs control). Stop clears the approval; a new connection starts unapproved in Button
   only.
6. **Granting files keeps the clipboard approval** (a file grant must not undo it).
7. **Sign-in screen.** The sign-in session has no clipboard channel.
8. **Host window.** The Access tab with the extra section fits on the real screen at its DPI, "A viewer last set it ..."
   appears after a write, and nothing is clipped.

## Current blockers and limits

- Draft PR #126. At `1afcc9e`, CI `44144389550` passed Android/native/security and
  functional control-plane checks; dependency audit failed. Earlier `c22dc2f` run
  `44142823589` has the same audit-only failure. High picomatch advisory
  GHSA-fc5q-39xc-vjpf had no published fix when checked; recheck authoritative
  upstream, do not manufacture 4.0.8 or waive the audit without a reviewed remedy.
- Automatic approval review rejected replacing the isolated VM web container,
  with only “blocked by policy.” No retry through another tool/route was made.
  The local-static browser test was a separate test, not a VM deployment. New VM
  viewer activation needs a permitted path; production/native feeds remain unchanged.
- The one-hour isolated backend has expired and is stopped, as intended. Do not
  remove the legacy STOP marker. Its replacement bounded preparation is separate.
- Pixel was observed unlocked with availability on, capture off and accessibility
  off at the documentation handoff. A restoration was not confirmed; inspect again.
  That was the prior documentation checkpoint; no device tests or OS changes ran
  in the subsequent source-development continuation either.
- Real-device install/admin/firmware prompts, hardware audio observation and any
  unavailable reference hardware remain genuinely human-dependent where tools
  cannot complete the supported OS flow. The owner supplied a development Pixel
  unlock credential, so do not repeatedly call its ordinary PIN entry a blocker.

## Phone-to-viewer file offer (November 17, 2026, evening)

Pixel 7a `8e6ad65` (release, same signer) on the isolated acceptance backend with
the 0bba353 viewer, relayed route. The owner's temporary passcode was used for the
device unlock. Consent with "receive files" checked; the phone's Send file action
opened the system picker; the 3,145,728-byte test file was offered as `send`, the
viewer accepted and saved it, and the SHA-256 of the received copy matches the
phone's source (80e8d42a…). Sharing was then stopped from the notification.
Earlier attempts that failed are recorded in the commit history: the first run
had no Send file action (notification built before the channel opened); a
second run cancelled because the picker's read grant expired (fixed with a
persistable grant released when the transfer ends). Still open: a
mid-transfer Pause/Stop/cancel check on the phone and sending over a direct route.

### Pause mid-transfer (November 17, 2026)

Pixel 7a release `8e6ad65`, 150 MB test file (157,286,400 bytes) offered from
the phone's sharing notification. The viewer accepted and streaming began; the
phone's Pause action stopped the stream at once (sender log: stopped with
allowed=false, cancel sent). The viewer showed "Cancelled" and its downloads
folder held no partial copy. Still open: Stop mid-transfer, direct route, and a
Pause that resumes into a fresh offer.

### Stop mid-transfer (November 17, 2026)

Same 150 MB offer on `8e6ad65`. Stop from the sharing notification ended the
session during the stream; the viewer reported that the file could not be
received because the connection closed and the partial copy was discarded, and
its downloads folder held no partial file. Pause and Stop mid-transfer now pass
on this relayed route. Still open: direct-route runs and a Pause followed by a
fresh offer.

### Clipboard copy from the phone (November 17, 2026)

Pixel 7a `77673ca` (release, same signer), accessibility control enabled for
Beacon Remote, isolated acceptance backend with the locally built viewer assets.
The phone's clipboard held a 22-character probe. The viewer's "Copy from
computer" request reached the phone; the phone log records "Clipboard read
requested: returned 22 characters" and sends that text back on the input
channel. The viewer's browser then refused the write with "Allow clipboard access
in your browser", because the automated test window lacked focus and clipboard
permission for that write. Still open: confirm the viewer copy in a focused
browser tab, and the reverse direction (viewer to phone paste) is typed input
only.

### Direct route (November 17, 2026)

The isolated acceptance backend normally forces relay-only ICE. For this run its
ICE transport policy was set to `all` through a compose override (the acceptance
container was recreated with the same compose layers; the override was removed
afterwards and the backend returned to `relay`). A Pixel 7a session (release
`77673ca`) with the locally built viewer reported the selected candidate pair as
`prflx / srflx` (a direct path, not a relay), with decoded frames advancing from
57 to 67 across two samples. The viewer's route label showed "Unavailable" for
this pair, which is a labelling gap to fix. Still open: a direct run on a second
network, and Windows direct-route acceptance.

### Clipboard copy from the phone, focused viewer (November 17, 2026)

Pixel 7a `77673ca`, accessibility control on, isolated backend on relay policy,
locally built viewer with its page brought to the front and clipboard
permission granted for the test origin. The phone's clipboard held a 22-character
probe. "Copy from computer" produced the viewer notice "Copied from the computer."
and the browser clipboard read back the probe text exactly. The earlier refusal
was the unfocused automated window, not a product fault. Viewer-to-phone paste
remains typed input.

### Ordinary control on the Pixel, after the consent fix (November 19, 2026)

Pixel 7a Android 17 with a signed release build from `7c59256`, isolated acceptance
backend from `980d089` (diagnostic logging only), fresh owner test account. The
owner approved Allow once with the control box ticked and Android's screen-capture
prompt accepted.

- Control granted on the host: "Control decision: capability=desktop:control
  allowed=true", and the input channel reached OPEN.
- Viewer showed live relayed video (576x1280, first presented frame 1.6 s after
  approval). A remote tap on the phone's Connection details row changed the phone's
  screen, which was checked by comparing screenshots (no UiAutomator).
- Stop from the viewer ended the session, and the host released capture.
- Result file: `pixel-control-2-result.json` in the private preparation folder. Its
  `source` and `backend` fields are stale template labels and do not describe this run.

Not covered by this entry: remote typing, control expiry, accessibility loss,
lock, and resume after a dropped connection.

Harness finding: `uiautomator dump` unbinds Beacon's accessibility service, which
Beacon reads as permission removed and ends sharing. Acceptance tooling must not use
UiAutomator while a control session is active.

### Pixel re-pairing and control after factory reset (November 19, 2026, evening)

Pixel 7a was factory reset and signed in again. The signed release build from
`7c59256` was reinstalled, restricted settings was allowed, and accessibility was
turned back on. A fresh one-use code was entered on the phone and the server address
was set to the acceptance origin before pairing. Inventory then showed exactly one
Pixel acceptance device.

- Ordinary control passed again on the re-paired device: live relayed video, a remote
  tap changed the phone's screen (checked by screenshots, not UiAutomator), and Stop
  ended cleanly.
- Remote typing did not pass yet. Keys sent through the viewer did not reach an
  editable field in the Settings search row. The harness needs a text field that is
  focused on the phone before typing starts.

The phone screen was locked during the run, so the lock screen needed the temporary
passcode before Beacon could be reached.

## Peer identity (ADR 0061) - device checks

Built and unit-tested November 26, 2026 in advisory mode; none of this has run on a device. Needs the backend with the
`peer` schema deployed first (the old backend rejects an offer that carries it), then a signed Windows host.

1. **First use.** Connect to a Windows computer: the status line says the computer's identity was checked and shows its
   key code; reconnecting shows nothing. The code is stored in the browser under `beacon-remote-computer-keys`.
2. **Unsigned host.** An older host (or Android) connects and the status line says it does not prove who it is yet.
3. **Hostile relay.** With a relay that rewrites the offer's SDP fingerprint, the viewer reports a failed proof.
4. **Changed key.** After re-enrolling a computer, the viewer reports a changed key and does not replace the pin.
5. **Strict mode.** With `localStorage.setItem("beacon-remote-strict-identity", "1")`, an unsigned or failed host is
   refused and a verified one connects.
6. **Resume and new generations.** After a reload or a transport retry, the next offer is signed again and verifies.
