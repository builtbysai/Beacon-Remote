# 0068: One continuous connection for the console (sign-in, desktop and back)

Status: accepted by the owner November 28, 2026 ("implement these and merge everything into one"). Built in stages
behind `CONSOLE_CONTINUITY_ENABLED` (backend, default off) until the lab laptop passes the acceptance list below.
Supersedes the handoff in [signin-authority.md](../signin-authority.md) for trusted owner sessions once stage 3 lands.

## Problem

Today two separate programs serve one computer: the sign-in worker (SYSTEM, console session, Winlogon desktop only)
and the desktop host (the signed-in user). Each has its own connection. Moving from the lock screen to the desktop is
a handoff: retire the worker, prove its cleanup, wait for Windows to start the user's host, open a second connection.
On the lab laptop that took 13–19 s after a password, up to 80 s after a cold boot, and every bug in the proof chain
(the encoder release on November 28, for one) showed up as a failed sign-in. UAC prompts cannot be reached at all.
Other tools (AnyDesk, RustDesk, TeamViewer) keep one connection and follow the active desktop.

## Decision

For a trusted computer with unattended control turned on, **one connection follows the console's input desktop**:
lock screen, password prompt, the owner's desktop, UAC prompts, and back to the lock screen when it locks. The picture
changes source; the connection does not end.

### Stages

1. **Continuous console stream.** The sign-in worker keeps its connection when the console signs in, if and only if
   the signed-in user is the computer's owner. Its capture and input threads re-attach to the current input desktop
   (`OpenInputDesktop`/`SetThreadDesktop`) and recreate DXGI duplication when Windows switches desktops. The backend
   lease moves from scope `windows:sign-in` to `windows:console` instead of ending; renewal keeps the 15-second
   expiry. The viewer keeps the same view.
2. **One connection for every feature.** Files, clipboard, sound, printing and shared folders run in the user's own
   host (they need the user's token, profile and clipboard). They are carried over the same connection: the worker
   relays their data channels to the user host over an authenticated local pipe, without parsing their contents.
3. **One path.** The handoff and the second ordinary connection are retired for trusted owner sessions. Attended
   ("ask each time") computers keep the user host's own connection and its local approval, unchanged.
4. **Privilege split** (from [0063](0063-system-session-attach-threat-model.md)): the network-facing WebRTC stack
   moves out of the SYSTEM process into a low-privilege broker; the SYSTEM helper only captures and injects for the
   current input desktop over a narrow local channel.

## Stage 1 as built (November 28, not yet run on a device)

- Backend: endpoint state `owner-desktop` (migration 030); accepted only with `CONSOLE_CONTINUITY_ENABLED`, otherwise a
  signed report of it ends the sign-in authority at once. A live lease stays live in it. The heartbeat reply carries
  `consoleContinuity` only when on (installed hosts reject unknown reply fields). Tests cover both modes.
- Service: when the console is signed in and the user's token is the owner's (account id), it sends the worker
  `Continue` (lease, console, `DOMAIN\name`) instead of retiring it, keeps its checks satisfied on that console, and
  reports `owner-desktop` while unlocked. A different user, another console, Stop, Disable and revoke end it as before.
- Worker: capture and input follow the console's input desktop (`follow_input_desktop`), rebuilding screen
  duplication after a switch; an input event that crosses a switch is dropped (every
  press in the first 250 ms after it, December 24); a notice with Stop is shown on the
  owner's desktop (`signin_banner.rs`) before anything is shown or injected there. The worker re-checks the console's
  user by name every pass (it has no privileges); the service re-checks by account id.
- The lab fixture turns continuity on. Production does not.
- Known limits: none open for the notice. (Fixed since: the notice is a DPI-aware compact card that can be dragged; the view's title follows the desktop it shows; on the
  sign-in screen and at an administrator prompt keys are complete taps and modifiers are only remembered; on the owner's
  own desktop they are held as the person holds them (December 28), and let go before the first key after a switch, when
  nothing is heard for 1.5 s and when the connection ends; and while continuing a
  release that finds Windows has switched desktops is still delivered, since a dropped button-up would leave a stuck
  drag on the desktop now shown, while every other event aimed at the old desktop is dropped.)

## Stage 2 plan and progress

The features run in the signed-in user's session process (they need the user's token, profile and clipboard); the
worker relays their data channels to it without interpreting the contents.

- Done (November 28): the feature transports talk through a local `Channel` interface (`windows-session/src/channel.rs`,
  because WebRTC's `DataChannel` trait is sealed); `relay_wire` frames several channels over one stream (channel,
  kind, bounded length; refuses unknown kinds, out-of-range lanes and oversized frames); `channel::relayed` turns one
  stream into those lanes. Unit-tested over an in-memory stream.
- Done (November 28, lab laptop): files over the one connection. Once on the owner's desktop the worker opens the
  five feature data channels and copies each to its lane over `\\.\pipe\beacon-remote-relay-<session>`; the owner's
  `beacon-remote-session feature-relay` (started by the desktop host while trusted control is allowed, restarted when
  local files are allowed or withdrawn) serves the same transports as a live session. Pipe identity both ways: its ACL
  admits only SYSTEM and the owner's side checks the client's token is LocalSystem (the worker's hardened process
  cannot be opened by the owner, so its image path is checked only when readable); the worker connects only to the
  owner's installed session program running as the owner. The worker's own feature channels never end its scope.
  The owner's side counts the start message as the first sign of life, so a lane opened before the first "alive"
  still comes up. `e2e.mjs --file` passes: lock → password → desktop on one connection, then a file sent from the
  viewer lands in the owner's Downloads\Beacon Remote.
- Done (November 28, lab laptop): live permissions and the clipboard over the one connection. The worker passes the
  server arbiter's prompt, dismiss and commit to the relay's control lane, and the relay's options and decisions back,
  strictly (only once answered, only the relay's scopes, never control or recording). The viewer says hello once the
  feature channels arrive and shows Send/Get clipboard. The relay is a second helper of the owner's host window, so
  its "More access requested" question appears there and the answer returns to it. `e2e.mjs --clipboard` reaches the
  owner's prompt and cancels; with `--approve`, the owner clicked Allow once and the clipboard was set (3.6 s and
  0.5 s).
- Done (November 29, lab laptop): shared folder and printing in the one view (`e2e.mjs --drive`, `--print`), and the
  owner's one-time setup: turning on trusted control for the first time also allows files and tools, and the relay
  then grants files, clipboard, the shared folder (Downloads\Beacon Remote) and the default printer without asking.
  Any other account, or a computer whose owner turned tools off, still asks.
- Done (November 29, lab laptop, owner-checked): privacy mode. The worker draws a black overlay excluded from capture
  on the owner's desktop and tells the relay over the control lane to block local input; the relay holds low-level
  keyboard and mouse hooks on its own thread (the worker's restricted token is denied hooks and `BlockInput`).
  Ctrl+Alt+Del and any desktop switch close the overlay and release input; ending the session always does.
- Done (November 29, unit-tested; the lab laptop has one screen): monitor switching. The display message lists the
  monitors and the one shown; the viewer's toolbar cycles them and input follows the shown monitor's geometry.
- Done (November 29, lab laptop): the pointer is drawn by the viewer (the worker sends its shape as a PNG of at most
  ~2.6 KB, because the connection caps messages at 4096 bytes; a 32x32 arrow is 277 bytes), the owner's clipboard is
  automatic, and files can be dropped on the picture.
- Done (November 29, lab laptop): a fresh sign-in (after a restart or sign-out) stays on the one connection: the worker
  waits up to ~5 s for the console to become the owner's instead of ending (password to desktop 1.0 s).
- Next: the UI tree in the one view.

## Stage 3: one path (November 29)

Connect to an already-unlocked trusted computer uses the same connection. With continuity on, a signed-in console with
nothing running can be asked like a locked one: the backend counts it as wakeable; the sign-in service, on that
request, checks by account id that the console's user is the owner and starts a worker attached to the owner's
desktop (the owner's name passed to it hex-encoded; it follows that desktop from the start, and its Disable notice
waits unseen on the console's sign-in desktop for a lock). A ready worker on the owner's desktop is connectable and
gets the lease. The web app opens the one view for it; an attached worker that never gets a lease stops after a
minute. A continuity backend states continuity in every heartbeat reply, and the service keeps its last known value
when a reply says nothing. Lab laptop: Connect to the unlocked desktop opens the one view on the desktop (first picture
8.7 s), and lock → password → desktop still passes. Attended ("ask each time") computers keep the desktop helper and
its local approval.

## One process (November 30)

With continuity on, the one connection is the only path for a trusted computer; nothing hands over to a second one.

- **Handoff retired.** The sign-in service no longer offers a desktop handoff when its worker's console signs in; it
  only retires a worker that can no longer follow. The backend does not register the handoff routes with continuity,
  and the web app neither attempts one nor falls back to the desktop helper: if no worker answers in time it says so
  ("did not answer in time"), and Connect is tried again.
- **Another account.** A signed-in console whose user is not the owner is a state of its own, `other-user` (migration
  031). The heartbeat reports it, the worker sends `ended: another-user` when it ends for that reason, and the viewer
  watches the computer's state every 2 s; every path ends with "Someone else signed in on this computer". Connect while
  another account is on the console says so at once instead of waking anything.
- **Switch user.** The worker on the owner's desktop ends when the console moves to another session (it never follows
  a session other than the owner's). The viewer then follows to the sign-in screen that replaces it, allowing 8 s for
  the computer's report to catch up, and ends with the message above if another account signs in there.
- **Wake by long poll.** The sign-in service asks about wake requests on its own thread, and the server holds that poll
  for up to 15 s (`waitMillis`, not signed: it changes only when the answer comes), answering the moment the owner's
  Connect arrives. It asks only while there is something to wake: a locked console, or the owner's unlocked desktop
  with nothing running.

Lab laptop (owner present for the switch): fresh sign-in, lock → password → desktop (0.6 s), unlocked Connect with a
file, and Switch user to the owner's own account (followed to the sign-in screen, then "Someone else signed in"; the
worker's capture check refused the other account's desktop throughout) all on one connection.

## All monitors at once (November 30)

The monitor button goes through each monitor, then "All N monitors", then back to the first. In that mode the worker
opens one capture per monitor, keeps each one's latest upright picture and draws the monitors whose picture or
pointer changed onto one canvas, laid out as Windows arranges them (physical pixels, one scale for all so the whole
fits 3840x2160, each canvas pixel the average of the pixels it covers). The pointer is drawn into the picture (the
viewer shows a small crosshair at the mouse), and input spans the virtual screen. The viewer asks for it only when the
display message carries `canShowAll`, because an older worker ends the connection on a message it does not know.
Unit-tested (layout, placement, the button's order); the single-monitor path, which now shares the per-monitor grab,
passed lock → desktop and an unlocked Connect with a file on the lab laptop. The combined view needs a second monitor
to check.

## The picture: first frame, resolution (November 30)

A hardware encoder is proven with a few blank frames before use; its own first keyframe went out with them, so the
browser waited up to a keyframe interval (2.4 s measured) for a picture. A fresh encoder's first real frame is now
forced to a keyframe. On the owner's desktop with a graphics-card encoder the picture is encoded at the screen's own
resolution (up to 3840x2160, bitrate in proportion, at most 16 Mbit/s); the sign-in screen stays Full HD. The encoder
follows monitor switches and all monitors at once; after a size change the capture reopens so a whole picture is sent
at once, the display message is sent again with the new size, and the viewer drops input (never aims it with the old
size) for up to 3 s while the picture follows. Lab laptop: unlocked Connect to picture 3.1 s (from ~6.3 s), keystroke
to picture 270 ms median, monitors of 1440x900, 1920x1080 and 1080x1920 each at their own size, then all at once. A
high-bitrate refresh of a still picture was tried and measured no sharper, so it was dropped: the softness came from
shrinking the screen into Full HD.

## What stays true (security invariants)

- **Who:** only the paired owner's browser login, only with standing trusted policy and control allowed, only while
  the console user is the owner. Another user signing in, a console switch, logout, policy lowering, revoke, Stop and
  local Disable each end the connection at once, exactly as they end a sign-in lease today.
- **Visible:** a sharing indicator with Stop is on whichever desktop is shown, including the owner's desktop (the
  worker draws it there itself; it does not rely on the user host being started).
- **Short authority:** the lease still expires every 15 seconds unless renewed; a lost viewer ends media and input.
  Renewals go on for five minutes at most on the Windows password screen and, once the computer reports its owner's
  desktop, for as long as any session (`SESSION_MAX_HOURS`, 12). Until December 26, 2026 the five minutes applied to
  the desktop too, so the connection dropped and came back every five minutes (found on the VM).
- **Input released** on every desktop switch and on end, as the sign-in input does now.
- **Logs** keep session ids, decisions and counts only; never pixels, keys or tokens.
- **UAC:** reaching UAC prompts is a deliberate consequence of following the input desktop for the owner's own
  trusted computer. It is in scope only for owner sessions with control; view-only never injects.

## Risks accepted, and their mitigations

- The SYSTEM worker now handles the owner's desktop as well as the sign-in screen, so a bug in its network code has a
  larger reach. Mitigation: stage 4 splits the network code out; until then the worker's media and input code paths
  are the ones already reviewed for the sign-in screen. The flag stays default-off in code; production has it on at the
  owner's request (November 29).
- Desktop switching races (a switch between capture and inject). Mitigation: input is dropped, never redirected,
  while the input desktop is changing; held keys are released on the old desktop first.

## Acceptance (lab laptop, before turning the flag on anywhere)

Locked → password → desktop with no second connection; desktop → lock → password → desktop; UAC prompt approve and
deny; another user signing in ends it; Stop, Disable, revoke and logout each end it; restart and cold boot; the
indicator visible on each desktop; glass-to-glass latency recorded before and after.

Status (November 30): all of these passed on the lab laptop except a cold boot with Windows' automatic sign-in and lock
(restart and sign-out pass). UAC approval was checked by the owner with their own PIN; another account signing in was
checked both on the console and through Switch user. Latency: keystroke to picture 270–372 ms on the lab's internet
path.

Status (December 24, lab VM): the owner's tools now last as long as the connection. Before, files, the shared folder,
printing, the clipboard and the viewer's folder ended for good when a UAC prompt appeared or the computer was locked to
its password prompt, and only a new connection brought them back. While it is locked they now serve nothing and wait; at
the unlock they carry on. "Locked" is Windows' own word for the session, not whether the desktop receives input: Windows
draws the lock picture on the person's own desktop, so the old check still served the tools there, and failed during a
UAC prompt. A transfer under way when it locks stops, and the camera goes off, as before. Checked with `e2e.mjs --uac`
and `LAB_DEVICES=lock e2e.mjs --devices`. Another account signing in, on the same VM: Connect says so in half a second,
and signing in during a connection ends it within a second, with the reason shown. Open: after that switch the worker's
cleanup took longer than its 3.5 s limit (capture and the picture had stopped at once, and it still exited by itself).

Status (December 28, lab VM): a renewal later than 3 seconds, as on a computer busy with something else, still ended
these tools for good while the picture went on. They now serve nothing until the next renewal, and end after 20 seconds
without one.
