# How Beacon Remote is tested

Cheapest first. A change needs the layers that can catch its risk, not all of them. A green build, a mock, the emulator or
the virtual PC never proves a real device.

| Layer                             | What it proves                                                          | Command                                                                 |
| --------------------------------- | ----------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| Everything for the web and server | Format, lint, types, tests and build                                    | `pnpm check`                                                            |
| Backend integration               | Ownership, revocation, races and migrations on a real PostgreSQL        | `TEST_DATABASE_URL=… pnpm --filter @beacon-remote/backend test`         |
| Native                            | Rust format, Clippy, tests and release build                            | `scripts/Test-RemoteCi.ps1 -NativeOnly -SignInMedia`                    |
| Android                           | Unit tests, lint and build                                              | `sh ./gradlew :app:testDebugUnitTest :app:lintDebug :app:assembleDebug` |
| Browser reviews                   | The real pages against synthetic answers, at phone and desktop sizes    | `node apps/web/test-browser/{signin,workspace,appearance,auth}.mjs`     |
| Installer                         | Install, upgrade, repair and remove in a throwaway profile              | `scripts/Test-Installer.ps1`                                            |
| Lab                               | The real apps on the virtual PC and the emulator against a local server | [scripts/lab](../scripts/lab/README.md)                                 |
| Temporary support                 | Both people's side of a support session                                 | `node scripts/acceptance/support.mjs --login <file>`                    |
| Real device                       | The [queue](#real-device-queue) and [input matrix](#input-matrix) below | A person                                                                |

- `TEST_DATABASE_URL` must name a dedicated database that ends in `_test`; without it the integration tests are skipped.
- The browser reviews need Chrome (`CHROME_PATH`) and an idle computer: they time out during a native build. Pictures go to
  `REMOTE_DEV_STATE_DIR`. They make no account and touch no real device.
- `support.mjs` needs `--device ssh:user@host` for a second computer. Its login file holds a test account without two-step
  sign-in and is never committed. Without `--installer` it downloads what the site offers.
- In the lab, keep input to a named window, and type a password only for the test account while its own tile is selected.

## Recording a result

Add a line under [Latest results](#latest-results): date, exact build, device, network, what ran, median and p95 where
measured, and pass or fail. Then change the feature's row in [features.md](features.md). Failed runs count too.

## Real-device queue

| What                      | Needs                        | Passes when                                                                                                                            |
| ------------------------- | ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| First-time setup          | A second Windows computer    | One question, one administrator prompt; online after a restart; removed without leaving anything                                       |
| Lock screen to desktop    | A real computer              | Connect, password, desktop, administrator prompt and lock again on one connection                                                      |
| Cold boot, wake and sleep | A real computer with a cable | Off or asleep, then Wake and connect reaches the desktop; Sleep on its page puts it to sleep                                           |
| Phone wake-up             | A real phone                 | Asleep for an hour it answers Connect, also with the maker's battery saver on                                                          |
| Phone as a host           | A real phone                 | Allow, Pause, Stop, rotation, lock, files both ways; nothing is shared after Stop or a removed permission                              |
| Copy text from a picture  | A real phone                 | The text is right and lands on the clipboard                                                                                           |
| Several monitors          | A real computer with two     | Each alone and all together, also with different scales; one unplugged                                                                 |
| Monitors in windows       | A real computer with two     | Display › In its own window for each; click, type and copy in both; full screen; one unplugged; the connection cut for ten seconds     |
| Camera, sound, printing   | Camera, headphones, printer  | The camera shows in a call, sound is in step, a page comes out                                                                         |
| Change of network         | A phone on Wi-Fi and mobile  | The picture is back in seconds without a new Allow; the relay takes over when nothing direct exists                                    |
| Files                     | Any two devices              | 1 GB arrives with an equal checksum; a drop in the middle resumes; Cancel leaves nothing behind                                        |
| Between two computers     | Two computers, two networks  | A folder of 1 GB arrives complete with the page closed; restarting either one halfway carries on; the page says when it uses the relay |
| Go on elsewhere           | A phone and a PC             | "Go on here" opens the same tool and display; the first page says so and does not come back by itself                                  |
| Tunnel on a phone         | A phone and a PC             | A router's page opens, signs in and still works after five minutes; it closes with the tunnel and with End                             |
| Picture stays on the card | A graphics card              | The log says "picture stays on it" through a lock, a prompt and a monitor switch, and it is faster                                     |
| Encoder                   | NVIDIA, AMD                  | `beacon-remote-session.exe encoder-benchmark` says HARDWARE, and a five-minute session does not stall                                  |
| Two people                | Two accounts                 | Both see the desktop, one drives; removing one ends only theirs                                                                        |
| Emails and Google         | The owner                    | Readable in Gmail, Outlook, dark mode and without pictures; one Google sign-in; one save to Drive                                      |

### Lost connections in fifteen minutes

One computer or phone that shares, another device with the website, both with the release under test. Write down the build and
the two networks. Allow once at the start; **any second Allow is a failure**, and so is a picture that still moves on the viewer
after 5 seconds without a network.

1. Viewer: Wi-Fi off for 20 seconds, then on. The picture is back within 10 seconds and typing works.
2. Shared device: Wi-Fi off for 20 seconds, then on. The same.
3. Phone that shares: Wi-Fi off, so that it goes on over mobile data. The same.
4. Send a file of about 1 GB. Do step 1 in the middle, then step 2. It goes on where it was, opens, and has the right size.
5. Send it again, press Cancel halfway. Nothing of it is left in the folder.
6. Shared device: Wi-Fi off, press Stop there, Wi-Fi on. The website says "Session ended."
7. Connect again, then remove the shared device on the website. The session ends at once; the device says it was removed.

Passed means all seven. A failure counts with its step, the time and what both screens said.

## Input matrix

Checked with a harmless app, comparing what was typed or pressed with what arrived. Nothing is ticked for the current
release.

| Area       | Check                                                                                 | Windows | Android | Sign-in screen |
| ---------- | ------------------------------------------------------------------------------------- | ------- | ------- | -------------- |
| Typing     | A paragraph with capitals, digits, punctuation and Enter arrives exactly              | ☐       | ☐       | ☐ (password)   |
| Layouts    | AltGr characters (€), a dead key (é) and an input method                              | ☐       | ☐       | n/a            |
| Shortcuts  | Ctrl+C, V and Z, Alt+Tab, the Windows key                                             | ☐       | n/a     | n/a            |
| Escape     | Escape closes a remote menu; Shift+Escape gives the keyboard back                     | ☐       | ☐       | ☐              |
| Pointer    | Click, double click and right click hit the target at 100, 150 and 200 %              | ☐       | ☐       | ☐              |
| Drag       | Select text, move a file icon, move a window                                          | ☐       | ☐       | n/a            |
| Scroll     | Wheel and trackpad, both directions                                                   | ☐       | ☐       | n/a            |
| Touch, pen | Trackpad and direct modes, long press, two fingers; pressure changes the line         | ☐       | ☐       | ☐              |
| Games      | The view turns without hitting an edge                                                | ☐       | n/a     | n/a            |
| Rotation   | The pointer stays right after rotating a phone or changing monitor                    | ☐       | ☐       | n/a            |
| Stuck keys | After losing focus, Pause, Stop, a lost network and an ended lease nothing stays down | ☐       | ☐       | ☐              |
| Response   | Time from a key and a click to the visible result                                     | ☐       | ☐       | ☐              |

## Latest results

Different setups: do not compare the numbers with each other.

- **December 30, a real Samsung tablet (Android 13, 1200 by 2000) as the host, on Wi-Fi beside a PC, debug build of `51d9f341` and the page from the lab:** the first real Android
  device. Pairing, permissions, Approve once with control and files, picture 1152 by 1920 direct, 11 to 40 ms round trip, a tap played in 29 ms, turned sideways and back, screen off
  and woken by a tap on the page. 60 MB with the Wi-Fi off for 12 s at 63 %: back by itself about 7 s after the Wi-Fi was on, carried on at 64 %, equal checksum. Speed 1 to 1.8 MB/s;
  plain TCP to the same tablet gave 2.0. **Found:** the accessibility step ended on a general Samsung page without a word where to go on, the app said "phone" on a tablet, and a press on
  Beacon's own screens did nothing without a word (all three repaired). In the first minute pictures waited up to 780 ms before they were sent, later 0 to 62 ms: open.
  **Not shown:** waking by push over Wi-Fi (the lab's line went through the USB cable, which Android's deep sleep leaves alone), files from the tablet, copied text, unlocking,
  mobile data, Connect without asking.
- **December 30, lab laptop (Windows 11 Home, Intel graphics, 2736 by 1824 at 200 %) with the released `5df3c71f`:** a folder of 400 files and 319 MB to the virtual PC
  through the relay, every checksum equal, about 6.5 MB/s. 1 GB back with the network cut for 45 s in the middle: it waited, went on by itself about 25 s after the
  network was back, equal checksum. Clipboard text both ways exact, with ü, ß, ✓ and Japanese. Sound arrives, also with the laptop muted. Check named two things, both true in Windows. The
  terminal runs as the signed-in person. Ctrl+Alt+Delete, lock, password to desktop in 3.1 s; an administrator prompt was visible and refused with No. Update
  without questions: 22 s.
- **December 30, the same laptop, `fde9dcb9`, 1 to 3 ms round trip:** a browser that names all its addresses took the cable 20 of 20 times, an ordinary one 12 of 12.
  Connect to picture 2.8 s median (nine each; the PC beside it was building). Keystroke to picture at the full 2736 by 1824: 115 ms median, 143 to 152 ms p95 (two runs of 60). Of that 36 ms until the
  laptop has drawn, 27 ms to convert and encode, the rest line and browser. A moving picture of noise: 18 to 20 a second with 56 % of one core; still screen 28 %.
- **December 30, the same laptop, the picture no larger than it is shown ([0125](decisions/0125-no-larger-than-it-is-shown.md)), `a1b6c201`:** keystroke to picture 60 ms median, 71 and 73 ms p95
  (two runs of 60) where the build before gave 112 and 113, 132 and 136 ms minutes earlier. The picture came at 1176 by 784 instead of 2736 by 1824, and small text looks the same.
- **December 30, the same laptop, "Go offline" for the whole computer ([0126](decisions/0126-go-offline-means-the-whole-computer.md)), `95e0737c` and `b3993e59`:** the released build said "Stopped" and
  took a new connection 2.9 s later. Now the running session ended within half a second with "Stopped at the computer", and "Connect again" got nowhere in 22 s. It stayed offline after the app was
  started again, after it crashed (the service brought it back in 14 s or less) and with the screen locked. Go online: connected again in 3.8 s. Signed out while offline: the sign-in screen connected in 2.8 s.
- **December 30, the same laptop after a restart:** 40 s after Windows started both services ran. Connect at the sign-in screen, with nobody signed in, took 2.4 s, and the password led to the
  desktop on the same connection. **Found and repaired:** the app showed its window instead of staying in the tray, because the taskbar was not there yet; and when the app was closed and
  opened during a session, Files and the terminal did not come back. Now they do, 5 to 20 s after it is open (14 s in the one try).
- **December 30, the same laptop, privacy, camera, health:** the cover fills the screen, keeps out of the viewer's picture, leaves Stop on top and is gone when the session ends. That its keyboard is
  blocked was not tried by a person. The browser's test camera arrived in a recording on the laptop after 0.2 s, about 19 pictures a second of 20. Memory and free space agree with Windows.
- **December 30, the same laptop asleep (modern standby):** Sleep on its page put it to sleep in 2 s and warned that nothing at home can wake it. It stayed online, and Connect
  failed: [0124](decisions/0124-awake-while-used-and-asleep-is-said.md). Windows had stopped all programs there 22 s after Sleep, and lets no service switch the screen on, so nothing can
  connect until a key is pressed. With 605c42e7 the site says "Asleep since …. Press a key on it." 28 s after the laptop slept, instead of "Locked" with a sign-in button that
  could not work. It stayed so without flicker, and the site knew within a second when the power button was pressed. Then Connect showed the password prompt in 3.7 s.
- **December 30, the same laptop, failures found:** 3 of 5 connections failed while the viewer's PC was busy, because the server closed a connection with more than 16
  addresses waiting. A browser that names all its addresses went through a private network 10 of 10 times beside a cable
  ([0123](decisions/0123-cable-before-wifi-before-a-vpn.md)). Characters that come without a key (€, é, emoji from the Windows touch keyboard) were dropped by the page. All
  three are repaired after `5df3c71f`.
- **December 30, the same laptop, one window alone (`4754446c`):** sharp and in the right place at 200 %. 420 keys with alternating capitals, 5 and 35 ms apart, arrived complete and in
  order in a plain text window. Windows' new Notepad lost letters and capitals from it. It does so without Beacon too, with the same keys
  from a script on the laptop, though less often.
- **December 30, copies arriving on Android, virtual phone (Android 16) and virtual PC, only a relay between them, development build:** 42 MB and a folder of 402 files from Windows
  with equal SHA-256 and names. The page was closed as soon as they ran. Went on by itself where it was after cuts of 5, 12, 15 and 35 s (20 to 46 s until it moved again), after the app was
  killed and after it was updated. Too large: refused at once. Room that ran out halfway: ended, nothing left over. The same name got a number. Stop in the notification ended both sides
  and took the half folder away. About 1 to 2 MB/s, with packets lost in the virtual phone's own network card: no measure for a real one. Once two attempts were needed to meet again; the
  cause was not found, and the app now logs it. Not tried: a real phone, mobile data, a phone that sleeps for hours, 1 GB to the end.
- **December 30, copies and the shared folder on Linux, virtual X11 desktop and virtual PC, only a relay between them, development build:** 5 MB Linux to Windows and
  42 MB back with equal SHA-256. A folder of 403 files, 1.1 GB, Windows to Linux at about 4 MB/s, with Linux's network silent for 15 s halfway: it went on by itself where it
  was, all contents and dates equal. Stop in the Linux window: ended on both sides, nothing left over. Shared folder: chosen, declined, run out after a minute, a name that is not
  there. The remote person's clicks on the chooser did nothing. Not tried: a real Linux PC, two real networks.
- **December 29, virtual PC, `8a1a3420`:** let in by hand, the computer's own network silent for 15 s: back in two seconds, no second
  Allow. Silent for 40 s: **the sharing program crashed when the line came back** and the session ended. Cause: Windows unloads screen
  capture when the last capture ends, and the program kept its address. Older builds crashed the same way seven times on this virtual
  PC since December 26. Reproduced in a test and repaired: the program now holds Windows' components as long as it runs.
  With the repair (`66e1c918`): 40, 25, 40 and 60 s on one Allow, picture and control back within about two seconds each time.
- **December 29, virtual PC, `66e1c918`, a 1 GB file while the computer's own network fell silent for 5, 30 and 90 s:** first run failed, because the
  page ended the session at the fourth lost input line within a minute. Now only a line that breaks again right after opening counts.
  Second run on one Allow: carried on by itself each time, equal SHA-256.
- **December 29, the viewer's line silent, virtual Linux computer:** nothing closes, no byte passes, as when a phone leaves the Wi-Fi. Release `b1781249`
  ended the session on the computer after 6 s (with control) and 15 s (watching), so the viewer found nothing on its return. Repaired, on the owner's
  word that an approval lasts until the session ends: after 12, 20 and 25 s picture and control were back about 2 s after the line, typing worked, also
  when only new connections got through (Wi-Fi to mobile data). Watching stays watching. Stop at the computer while the viewer is away ends it. Not run: Windows, a phone.
- **December 29, the first session after setup, virtual phone (Android 16, test build):** the app asked for sound and for smooth video at once, and answering
  both after somebody was let in ended that session: Android allows one capture at a time. Now one question follows the other, and neither starts
  a capture while a session allowed by hand runs. Freshly paired and tried both ways: the session stays. The signed app of release `b1781249` updates over the one before and opens.
- **December 29, a computer removed on the site while its own network was gone, Linux app (virtual), let in by hand:** the session was over 27 ms after the removal; back on the
  network the computer was refused for good, captured nothing more, and says that it was removed. "Add it again" is its main button now, and
  adds it. That and the phone's "Pair again" now start at the server the device was removed from; both had gone back to the usual one, which is wrong with a server of one's own.
- **December 29, a computer's own network gone, Linux app (virtual), let in by hand with control and files:** 10 and 40 s: the session ended after 3 s; now it is back
  about 2 s after the network, without a second Allow, and the page says "Waiting for" and the computer's name. A 30 MB file cut that way went on and arrived with an
  equal checksum; typing works after the return. Stop pressed without a network works at once, and the site says so once it is back. The program killed outright: the
  session ends after 17 s. Gone for more than two minutes: over on both sides. Windows shares this code: its own tests (return, refused, stopped while away) pass, the run on the virtual PC waits for its
  network card. Not run: a real computer, the connection to the sign-in screen.
- **December 29, old access after a removal, virtual phone (Android 16, test build), during a session let in by hand:** removed on the site while connected, and
  removed while the phone had no network. The session was over 18 to 27 ms after the removal, the capture stopped, and the returning phone was refused. Repaired: the phone
  then offered only "Go online", which cannot work, and once said "Available to connect"; it now says "Removed." and leads back to pairing. Not run: a real phone.
- **December 29, the phone's own network gone, virtual phone (Android 16, test build), let in by hand:** the session ended at once; now it returns by
  itself within 3 s of the network after 5 to 20 s, also through Android's own change from mobile data to Wi-Fi. A 30 MB file cut that way arrived with an equal
  checksum; 1 GB was refused by name for want of space. Stop pressed without a network holds, and the site says so once it is back. The screen now says that
  nobody sees it meanwhile, and Stop keeps its place. The app started again ends such a session (server test). Files run at about 0.5 MB/s there: 70 % of
  the time goes into the emulator's slow clock, so this says nothing about a real phone. Not run: a real phone, 1 GB to a phone.
- **December 29, files under stress, Linux `b1781249` (virtual), files allowed, no control:** 1 GB while the viewer had no line for 5, 30 and 90 s:
  the same file went on from 26 and 41 %, equal SHA-256. Found and repaired in the page: it stood still for over ten seconds after each return while it read
  everything again (now 3 s to go on, from 51 %), and for half a second at a time while sending (now about 20 ms, 7 % slower). The same name again
  is kept beside the first. A full disk is named before anything is sent, an empty file arrives, Cancel and Stop there leave no partial file.
  - By design: a session allowed by hand ends when the _computer_ is without the server for 3 s.
  - Not run: the same on the virtual Windows PC (its network card stayed off after a 5 s cut made by the test) and on phones.
- **December 29, signed `b1781249`, virtual PC and virtual Linux desktop, at a server without a relay:** installed over the last release, a new
  browser approved, connected without asking, picture and controls there; Linux asked and connected. The website first refused a server that
  names no relay at all; repaired in `34a8aaef`.
- **December 29, an own server (Ubuntu 24.04 in WSL; a name of the lab only, so the certificate was Caddy's own, and the computer reached the
  server past it by a plain local entrance):** set up from a clone, first account by its link, a Linux computer added, a session with a direct line
  and one through the relay with nothing else allowed. Open to the outside: only the website and the relay. Update with a changed database; an
  update that does not build and one whose database step fails: the old version kept running with its data. A damaged backup changed
  nothing. Back to the version before the change, with the older backup restored. Found and repaired: the relay had room for half a session, a
  computer with many network adapters left the browser no place at the relay (also on the live site), the server named the project's
  STUN server, and `beaconctl` could not be started after a clone. Not tried: the internet, a public certificate, Windows and Android
  against it, email.
- **December 29, Linux, a virtual X11 desktop (Ubuntu 24.04 in WSL, Xvfb, openbox; not a real PC), package built on 22.04:** installed,
  upgraded with the account kept, uninstalled. Added by browser and by link; asked with the window hidden, declined, timed out after two minutes,
  allowed. Picture, mouse, right button, wheel, keyboard with characters beyond ASCII, Copy text, files both ways with equal checksums, one of two
  monitors and both, Stop, Pause. Locking ended the session; the remote person could not press Beacon's own buttons; ending the window
  program ended sharing. Removed from the website: key gone and confirmed. Not tried: a real desktop such as GNOME on Xorg, a real
  graphics card, hours of use, sign-in autostart.
- **December 29, virtual PC, signed `ddd0740f`:** removed from the site, the app was gone by the first look, known browsers
  included, and a file it does not own stayed. The installer with the account's code: one press, in the account within 2 s, starts with
  Windows. Before `ddd0740f` it did not after a removal, because an empty folder counted as an install.
- **December 29, SSH and VNC, virtual PC with the released app `ddd0740f`:** SSH reached a server, showed its key and remembered it; the login itself was
  not tried. VNC to a small test server: wrong password refused, right one accepted, picture in colour, a click at the right place, typing from a
  phone's keyboard including €, closed at both ends. Not yet a VNC server of a real product.
- **December 29, troubleshooting, virtual PC with the released app `ddd0740f`:** its line held to 0.7 Mbit/s: "Slow line" after about ten seconds,
  the round trip was 0.8 to 0.9 s. Held to 0.04 Mbit/s: several tries, then "Connection lost. It is online, but the line to it does not hold."
  The line for lost packets was shown with made-up counters in the browser, not with real loss.
- **December 29, known browsers (0112), virtual PC `3a1a22d9` and test phone (debug build):** an unknown browser is asked about; once
  allowed it connects without a question in 1.0 s and 1.9 s; without the proof the connection ends; a strange key is asked about.
- **December 29, contrast of every form, Chrome, light and dark, 1280 and 390 wide:** field edges 1.06 to 1.23 before, 3 or more
  after; no text under 4.5. In a live session the viewer's End button was 3.08 and is fixed.
- **December 29, virtual PC with a software encoder, three viewers, `34415197` before and `bd936195` after:** still screen 217 %
  of a core and 5.5 Mbit/s before, 54 to 90 % and 0.6 to 1.1 Mbit/s after (the owner alone: 27 %). Moving window 240 % before,
  223 to 259 % after: unchanged.
- **December 29, virtual PC, three viewers and one shared picture (0116), against the live `b155db43`:** moving window 26 to 29 pictures a second at
  720p to 1080p for all three, 10 to 17 at 360p to 720p before; each further viewer 4 to 6 % of a core. Pause, prompt, a withdrawn right, a killed
  encoder and Stop: [0116](decisions/0116-one-picture-for-several-viewers.md).
- **December 29, the same, 1 Mbit/s with 5 % loss and 100 ms more, moving window, `34415197` before and `a5114839` after:** the
  owner's first 12 s went from 0.3 pictures a second with a round trip of 22 s to 20 with 0.22 s; a helper's from 2 with 11 s to
  7 with 0.27 s. A good line and one of 10 Mbit/s: 22 to 23 a second, as before. The loss is the browser's own simulation.
- **December 29, virtual PC and test phone, `bd936195`:** a program's message box on phone and bell 66 s after it came up; opened
  from the bell, answered, gone from the phone within 1 s. Somebody asking to connect: on the phone after 17 s, gone 2 s after
  they gave up, Allow pressed from the bell.
- **December 28, baseline, virtual PC with a software encoder at 1080p, one viewer on the same PC, `220787d`:** Connect to picture
  1.66 s median, 1.85 s p95 (13 of 13). Keystroke to picture 87 ms median, 98 ms p95 (60 of 60). One core busy: 27 % on a
  still picture (70 % before this build), 8 % with only files, 3 % with nobody connected. Memory 157, 29 and 13 MB.
- **December 28, test phone (emulator):** 60 MB sent to it, its network off for 5 s a third of the way: carried on from there by
  itself, equal checksum. Moving from mobile to Wi-Fi in the middle: back after 3.7 s.
- **December 28, virtual PC, `abef870`:** only the files: open 1.6 s after the click, no picture taken after 3 s, 60 MB sent in
  5.2 s with an equal checksum, Show desktop at once. Locked meanwhile: the lock screen came by itself, and the files again after
  signing in.
- **December 28, virtual PC, `34415197`:** the word "off" left 14 ms after Windows announced a restart. Connection details in
  the viewer for Windows computers, also after 15 s without a line: "Last reconnect: Just now (1 in this session)".
- **December 28, virtual PC, `d41c17a4`:** crashes on purpose: session program back after 4 s, sign-in service 6 s, desktop
  app 6 s, availability service 61 s (its second crash that day). Quit and Task Manager keep the app closed.
- **December 28, virtual PC, `9847963e`:** three files, 240 MB, 12 s without a network in the middle: the list went on by itself,
  equal checksums. Prompts on the phone: alert after 10 to 12 s, tap to picture 2.4 to 2.6 s, gone from the phone 1 s
  after an answer at the computer.
- **December 28, virtual PC, `bbc07a0e` ([PR 357](https://github.com/builtbysai/Beacon-Remote/pull/357), not live):** health, almost-full alert, lock, sign
  out, restart and reconnect passed. Terminal with 300 ms delay: opens in 19 to 35 s at 256 kbit/s, not at all at
  128 kbit/s with 2 % loss.
- **December 25, virtual PC, `f947dc0c`:** three viewers for 227 s, 28 changes of driver, no dropped owner; processor about
  60 % busy.
- **December 25, virtual PC:** keystroke to picture 71 ms median, about 38 ms of it the virtual screen itself.
- **December 23, the owner's PC to itself (i5-1145G7, 1080p60), `428062f`:** 55 ms median, 67 ms p90, 60 of 60 keys; Connect to
  picture 2.3 s. Emulator: back 6.3 s after an app update, 3.8 s after 12 s without network.
- **December 1, lab laptop, `4144c65`, 45 ms round trip:** 127 ms median, 202 ms p90; the computer's own part 32 ms; password
  to desktop 1.0 s. `perf/latency-path` the same day: after a restart BeaconTest signed in through the viewer.
- **December 30, a tunnel's page on a phone, virtual phone (Android 16, Chrome 159, test build) to the virtual Windows PC through a relay:** in a second tab the tunnel died after one minute. In
  the app's own window it answered 18 of 18 times over nine minutes. Password question, unverified certificate, outside link, Back, rotation and dark mode behave; End closes window and port.
  Each connection to "localhost" took two seconds, because Windows waits that long on the unused IPv6 address; repaired in the PC app, shown by a unit test only. Not run: a real phone, a real router.
- **November 30, lab laptop, `9261047`:** unlocked Connect to picture 3.1 to 3.2 s, locked 4.7 to 5.2 s; three monitors one at a
  time and together; Switch user never showed the other account; the owner approved an administrator prompt in the view.
- **November 17 to 19, Pixel 7a:** picture, touch, typing, rotation, Pause, Resume, Stop, lock; 3 MB each way with equal checksums;
  Stop in the middle of 120 MB left no partial file.

Older results are in git history before December 28, 2026 (`docs/history/testing-ledger-2026-11-30.md`).
