# Windows agent

The current executable offers interactive `pair`, visible `run`, and deliberate
`forget` commands. Enrollment returns a stable server-issued machine UUID;
Ed25519 keys persist in `%LOCALAPPDATA%\BeaconRemote\identity.dpapi`. Reconnect
uses capped exponential backoff with jitter and request timeouts. TLS validation
is mandatory; redirects are rejected; HTTP is permitted only on loopback for
development. Windows time must be accurate for signed presence.

There is no service installation, elevated input, autostart, tray UI, remote
control, installer, or automatic updater yet. Exiting the visible agent stops
presence. Development binaries are unsigned.

The agent opts into a bounded signed-heartbeat long poll for pending requests.
The backend wakes it after a new request commits, rather than waiting for the old
15-second sleep. A handled-request cursor suppresses redelivery while consent is
open, and the next distinct request wakes immediately. The server waits at most
15 seconds outside the database pool; the client request timeout is 25 seconds.
Older or media-disabled backends retain the 15-second polling fallback. Network
failure still uses bounded backoff. Consent follows authenticated signaling;
no capture starts merely because a notification arrives. See
[the request delivery decision](decisions/0009-prompt-request-delivery.md).

The separate `beacon-remote-session` helper adds a local attended capture spike.
Run `displays` for physical dimensions/DPI, or `capture-benchmark` for a visible
consent dialog followed by ten seconds of primary-display capture with a Windows
border. Ctrl+C stops early. It reports real frame/update measurements and exercises
the in-memory snapshot interface; it saves/uploads no media. Initial real-machine capture and
deadline shutdown passed; see [measurements and remaining checks](history/validation-2026-10-09.md).

The media branch now offers a two-minute primary-display view request. The native
helper requires a valid server grant, local Allow viewing consent, a visible Stop sharing
window, a connected peer and a live renewable lease before starting WGC. No
microphone, input or recording is enabled. The synthetic video path and local
Stop passed; actual local desktop viewing acceptance also passed. The owner later reported Android/T-Mobile forced-relay desktop viewing and Stop; the complete interruption and sustained-performance matrix remains pending. Source validates and passes
session-bound TURN credentials and the all/relay policy to native RTC configuration.
Use matching agent/helper and backend versions; previous helper artifacts reject
the new strict grant fields. Native compilation, Clippy and tests passed Windows
CI for `543988f`; Microsoft C++ Build Tools and the Windows SDK are now installed locally; see the latest security review for current native validation. UDP TURN is supported;
TCP/TLS TURN is rejected because the current RTC driver skips those transports.
Browser-only forced-relay synthetic decoding and Stop passed on this Windows PC,
with an existing Tailscale route on the native side. Dual-relay and distinct-public-
network desktop acceptance remained unresolved at that point. The later concrete
relay-address fix passed dual-relay synthetic decoding with relay/relay selected;
the later Android/T-Mobile desktop report covers one distinct-network session. Native diagnostics expose state names
and lease-expiry reasons only, never grants, SDP or candidate addresses.

Development helpers now belong to an unnamed, non-inheritable Windows job with
kill-on-close. Assignment precedes sending the grant through stdin and fails
closed. Windows terminates helpers if the agent is forcibly stopped, even when
Rust cleanup cannot run. Existing consent, visible Stop and monotonic leases
remain required. A native process-boundary check verifies job-close termination;
Windows CI formatting, Clippy, process-boundary tests and release build passed at
`e111946` in [run 38078446154](https://github.com/builtbysai/Beacon-Remote/actions/runs/38078446154).
The matching agent/helper then decoded synthetic video over relay/relay through
patched Coturn 4.13.0. Forcibly terminating only the fixture agent also terminated
its observed helper process; Chrome showed Session ended, PostgreSQL stored ended,
and reconnecting the old browser grant returned 403. No desktop was captured.
No service, privilege escalation or job breakaway is introduced.

Next measure streaming FPS, memory/CPU, acquisition latency, DPI,
rotation, cursor, desktop lock, display disconnect and device loss on real Windows.
Protect Windows Session 0/UAC/UIPI; do not capture secure desktop or inject into
higher-integrity windows by bypassing protections.

The attended capture path now denies consent/startup and clears cached frames
when Windows reports that the helper's desktop no longer receives local input.
Query failure also stops sharing. Unlocking never resumes an old request. See
[the desktop availability decision](decisions/0012-attended-desktop-availability.md)
for the OS-boundary regression and remaining real lock/secure-desktop acceptance.

Pending desktop requests now use a cancellable native approval window with
Decline focused by default. The helper keeps reading signaling while the person
decides; cancellation, disconnect, expiry or input-desktop loss closes the
prompt. Connection setup and the response share the original two-minute
monotonic deadline. Late approval cannot revive an ended request. See
[the consent lifecycle decision](decisions/0013-cancellable-attended-consent.md)
for protocol verification and the remaining actual Windows checks.

The matching helper can retain that original approval through a short browser
reload. It destroys the previous peer/capture worker and waits with visible Stop
for the original browser login, without extending the two-minute deadline.
Each media cycle owns its connection flag, so late callbacks from a closed peer
cannot authorize capture by its replacement. Local Stop gates both capture and
queued frames across cycles. Lock, expiry, revocation, missed renewal and restart
still terminate. See [ADR 0015](decisions/0015-active-viewer-reload-recovery.md);
actual matching Windows/Android reload acceptance remains required.

The later signed MSI should install a least-privilege service and interactive
helper, create restricted IPC, offer pairing/status/clean uninstall, and use
Service Control Manager recovery. Secure updates need a signed manifest, pinned
publisher identity, digest verification, downgrade protection, staged atomic
replacement and rollback. The owner must supply legitimate Windows code-signing
credentials before distributing signed installers. Never fake signing or instruct
users to bypass SmartScreen. No signing credentials belong in Git.

## One window (November 25, 2026)

The host shows one window. The Windows sign-in settings are a page inside it (Back returns), and a second launch brings
the open window forward instead of showing a message box. The temporary support program is a separate mode for a
different person and keeps its own window.

During a session the same window is the only window ([ADR 0059](decisions/0059-host-window-owns-all-ui.md)). The
capture helper (`beacon-remote-session media-host`) is headless: it draws nothing and reports what the person must
decide and what is being shared as one JSON line per message on its stdout (at most 4 KiB: `prompt`, `withdraw`,
`state`, `ended`). The host reads them (`session_hub.rs`), shows them as a page inside its window (`session_view.rs`),
and writes the person's answers on the helper's stdin (`answer`, `stop`, `pause`, `mute`, `revoke-extras`, `send-file`,
`alive`). The helper's ordinary output goes to stderr, so the protocol channel carries nothing else. The wire format and
the helper's side are `ui_protocol.rs` and `ui_bridge.rs`; the old consent window and sharing card are gone.

Invariants, covered by `ui_bridge::tests` and `ui_protocol::tests`; the host only sends messages, the helper decides:

- An answer counts only for the one pending prompt id, only the first answer, only with `allow` true, before the
  deadline, while the request is still pending, the grant has not expired and the input desktop is the shared one.
  Anything else, including a forged or repeated id, declines.
- Decline is the default answer: it is the focused button. Escape or Enter with nothing focused declines and never
  stops sharing.
- A malformed or oversized line, end of input, or Stop fails closed and ends the session.
- Liveness lease: the host sends `alive` from its own UI thread; the helper ends if none arrives for 5 seconds (5 seconds
  of startup grace), so a hung or killed host cannot leave the screen shared. Run standalone with no host, requests
  decline and no session starts.
- Stop, Pause, Mute and turning off extras are never behind another click. The window stays on top while a request or
  share is open and cannot be closed or minimized then; the closing control is Stop sharing.
- One request at a time; a second is declined. The request screen shows who, what, View only or View and control, the
  optional file, recording and sound choices, Decline and Allow once, and no Stop because nothing is shared yet. Once
  allowed it becomes the sharing screen in place; more access asked during a share is shown under Stop.

Checked on the Surfiena lab laptop on November 26, 2026: the request screen and all its options, the sharing screen,
Mute and turn off extras, Decline and Allow once on a mid-session request for control (a declined request leaves the
session view only and tells the viewer), local Stop, the helper ending within two seconds of the host being killed, and
the helper ending after about five seconds when the host process is frozen rather than killed. A viewer click did reach
the laptop, but the target button was not confirmed. Not yet exercised there: file send, recording, and light mode. Two
viewer-side oddities were seen and are not caused by this change: a session sometimes ended with "Media consumer
stalled" a second after the first video packet, and a finished session's card survives a page reload and swallows the
next click until it is closed.

## Layout of the host window (November 26, 2026)

A paired computer's window is one fixed size (it no longer grows and shrinks) with four tabs under the header:

- **Home:** the computer, its status, Start or Stop host, and who can connect without asking and whether unattended
  access is on.
- **Access:** two three-way choices, for your own account and for people you remembered (Ask each time, View only,
  View and control), each with a one-line explanation, and sending files.
- **Unattended:** what unattended access means, its status, set up or turn off, start at sign-in, start before Windows
  sign-in (administrator setup), and the Windows sign-in screen access page.
- **Support:** one-time support codes and the update check.

The same fixed grid is used on every tab. On a small, high-DPI screen the scale is reduced only as far as needed for
the window to fit its work area, so the bottom of a page (including Stop) is never off screen. The request and sharing
screens are separate pages of the same window (ADR 0059).

## Look of the native windows (November 25, 2026)

The host window (including its request and sharing screens), the sign-in page and the support window share `native_ui.rs`, so one set of tokens drives
all of them, following the web direction: cool-neutral window, soft tiles with no hairlines, pill buttons (ink for the
main action, a soft tile for the rest, a coral wash for danger), tinted capsule status and the monitor character in
the header (awake with signal arcs when reachable, asleep when stopped, surprised when someone is knocking). Dark mode
and high contrast keep the same structure; high contrast falls back to system colours.

## Installer lifecycle check (November 26, 2026)

`scripts/Test-Installer.ps1` runs the per-user installer in a throwaway profile (temp `LOCALAPPDATA`/`APPDATA`, a
test-only registry key, sandbox mode on) and checks 26 things: clean install, shortcut, Apps and features entry,
start at sign-in, installing over an install, upgrade while the old host is running (it is stopped, replaced, the new
version shows, an owner's choice to not start at sign-in is kept, the saved sign-in survives), repair of a missing and
a damaged program, and uninstall while the host is running (programs, shortcut, entry and saved sign-in removed,
files the installer did not create left alone). It needs no administrator approval and touches no real install.

Not covered, because they need administrator approval and real hardware: trusting the signing certificate, installing
and removing the boot service, the sign-in worker, cold boot and signed-out states, and crash or reboot recovery.

## One-step setup and removal (November 27, 2026)

- **Setup:** after pairing and turning on unattended access (no prompt), **Enable sign-in access…** installs the boot
  status service and the sign-in service under one administrator approval (`unattended-install`); **Repair service…**
  brings both up to the installed build under one approval (`unattended-repair`).
- **Uninstall at the computer:** one question, then one approval: the uninstaller runs `cleanup-local`, which elevates
  once to `cleanup-all <owner SID>`, from the protected copy under Program Files when it is the same version. That
  removes every sign-in and boot install owned by this Windows user (old pairings and interrupted removals too; other
  users' installs are untouched) and, with the last installation on the computer, the certificate trust. The app, its saved sign-in and finally the uninstaller itself go (the
  last after the uninstaller has exited; folders only when empty). Its message boxes open in front.
- **Removed from the website:** nothing is asked at the computer. The host removes the per-user app as before, and
  each SYSTEM service removes itself when its heartbeat is answered with the server's signed removal order
  ([ADR 0081](decisions/0081-signed-removal.md)). No HTTP status ever triggers it. The service writes a marker first and
  carries on at its next start if it was interrupted; the sign-in service also removes the boot service of the same
  installation. The uninstaller waits for both, tells the server, and only then removes the last files.
- **Fixed:** uninstall used to stop at "Unexpected sign-in private state" on any computer whose sign-in service had
  written its diagnostic log; the log is now the service's own to delete.

## Fewer administrator approvals per test cycle (November 27, 2026)

Read from the code, not yet tried on the laptop: installing or removing the boot service is one elevated action
(`boot-install` or `boot-uninstall`, one Windows prompt through `ShellExecuteEx runas`); nothing else in the host
elevates. So a cycle costs one approval per service install, and the way to spend fewer is to order the work:

1. Build one signed candidate containing every pending change (`Build-DevelopmentHost.ps1 -SignInMedia -RequireSigning`),
   so the service and its worker are replaced once, not once per fix.
2. Do everything that needs no administrator first, with the new per-user install: the host window, clipboard modes,
   peer identity and key codes, permission cards, files and the viewer. None of it prompts.
3. Only then install the service (one approval) and run the sign-in-screen checks that need it: reboot presence, the
   sign-in worker, the Open sign-in button and the wake-to-PIN click. Group the reboots: one cold boot covers presence,
   the sign-in stream and the signed-out state together.
4. Keep the installed copy under Program Files and signed; never point the service at a build folder to avoid a prompt.
   A change to only the viewer or the backend needs no host reinstall at all, so test those against the installed host.
5. Leave removal for last: `boot-uninstall` is its own approval.

## Boot availability service on Surfiena (November 26, 2026)

Installed from the host window's Unattended tab with Windows administrator approval on the lab laptop, then checked:
`BeaconRemoteAvailability-<machine>` runs as LocalSystem, starts automatically, and its program folder under Program
Files is read-only for ordinary users while the identity file under ProgramData is readable only by SYSTEM and
Administrators. The server recorded `bootState: starting` and kept it current (the field is only returned while the
service's heartbeat is under 45 seconds old). After a reboot, with nobody signed in, the service started on its own
and the server still showed the computer as not online but with a current boot heartbeat, so presence before sign-in
works. After sign-in the host window showed the option ticked from the real service state. Unattended access (owner
account, view and control, start at sign-in) was then switched on and a connection from the viewer started with no
click on the laptop. Removal of the service was not exercised.

Not available yet: connecting to the Windows sign-in screen itself (capture and input on the secure sign-in desktop).
That is the separate sign-in endpoint, which needs a build with the `signin-media` feature, the backend flags
`SIGNIN_AUTHORITY_ENABLED` and `SIGNIN_MEDIA_ENABLED`, and its own administrator setup. See
[the sign-in authority notes](signin-authority.md).

## Clipboard sharing (November 26, 2026)

The Access tab has a Clipboard section: **Off**, **Button only** (the default) or **Automatic**, with a line saying how
long ago a viewer last set the clipboard. The window is taller to fit it. The choice applies to the session in progress.
Writing the clipboard in Button only is a separate request the viewer makes and the person approves for that connection;
Automatic counts as the approval; Off refuses reading and writing. See
[ADR 0060](decisions/0060-windows-clipboard-modes.md). Not yet checked on a real window or device.
