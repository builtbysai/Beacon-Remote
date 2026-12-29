# Beacon Remote roadmap

Updated December 29, 2026, from the owner's product brief and competitive roadmap of that day. This is the one current plan. What exists and how
far it is proven is in [features](features.md); how to test is in [testing](testing.md); what is live is in
[deployment](deployment.md).

## Goal

A person reaches their own device quickly, does the task, recovers from a failure and disconnects safely: from a browser,
without cost, with sharing always visible. After a one-time setup the owner's computers answer from anywhere with one click,
locked or signed out included. The stretch goal for a keystroke to reach the picture is 25 ms on the same network.

Quality over feature count: finish and prove what exists before adding to it. The first connection should be dull and reliable; the
next useful task should need no desktop at all.

**Words for status.** _Live_: released. _Merged_: on main, not released. _Off_: released and switched off. _Virtual_: proven on the
virtual PC, the emulator or the virtual Linux desktop only. _Real_: proven on a real device, with the build named in
[testing](testing.md). _Planned_, _New_: not built. A build, a merge or an emulator run never makes something _Real_.

**Cost.** Everything here is free unless its row says otherwise. What costs money stops until the owner approves the exact amount.

## Now: prove the release

Everything merged up to 380 is live since December 29 ([deployment](deployment.md)). Merged and waiting for the next release: self-hosting repaired
(381), troubleshooting (382), SSH and VNC (383), and Linux computers (384). Off: saving to Google Drive (355) until one real save, administrator prompts for another
person (0097) and the separate network process (0069) until an independent security review. Crash reports (354) are off until a person switches them on.

No release since December 1 has been proven on a real device. That is the largest gap, larger than any missing feature.

## What the owner does

| What                                                                                       | Why                                                        |
| ------------------------------------------------------------------------------------------ | ---------------------------------------------------------- |
| On the PC: Go online, let it uninstall, install the new release, approve it in the browser | It was removed from the account on December 28             |
| Sign in to Google once and save one file                                                   | Then Drive can be switched on                              |
| One session with a real phone: wake-up, Copy text, a crash report, losing Wi-Fi            | Accepts 354 and 359                                        |
| One real session with monitors, camera, sound, touch and sleep                             | Nothing in the live release is proven on a physical device |
| Look at the emails in Gmail and Outlook                                                    | Accepts the emails                                         |

## P0: working remote access

In this order. Effort: S up to a day, M a few days, L more.

| #   | Work                              | Status                               | Next step                                                                                                                                                        | Done when                                                                                                                       | Effort |
| --- | --------------------------------- | ------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ------ |
| 1   | Stay online                       | 361 and 367, live                    | Every program of an installed app came back after a crash on the virtual PC; next, days on a real one                                                            | One broken answer or a crash never leaves a computer offline; a real PC back after sleep, restart and sign-out                  | S      |
| 2   | Take over after a lost connection | 359, live                            | An unlock lost once on a busy computer: changed, then 5 of 5 right after a cut on the virtual PC. Next, Wi-Fi to mobile, sleep and browser crash on real devices | After 5, 30 and 90 s without a line: back, or a clear end; one driver, no key left down, no old access alive                    | M      |
| 3   | Files that always arrive          | 360 and 368, live                    | A PC and a phone both carry on after a lost connection, on the virtual ones. Next, real ones                                                                     | 1 GB between a real PC and phone, cut in the middle, equal SHA-256; conflict, full disk, empty file and Cancel leave no rubbish | S      |
| 4   | A new baseline                    | Virtual PC measured, also with three | [Numbers](testing.md#latest-results). Next, a real PC                                                                                                            | Median and p95 for first picture, keystroke, reconnect, CPU, memory and bit rate; one viewer and three                          | M      |
| 5   | Adaptive picture                  | Works on a weak direct line, virtual | A full line is seen within a second and the picture waits for it. Next, a real weak line                                                                         | At 1 Mbit/s with 5 % loss the picture stays and input answers within a second                                                   | M      |
| 6   | Connection details                | Complete on the virtual PC and phone | It was missing in the viewer for Windows computers; now there under More, Details. Next, a real session                                                          | Route, delay, bit rate, loss, frames, decode time, last reconnect                                                               | S      |
| 7   | One capture for several viewers   | A still screen is cheap now          | With movement three still cost 2.3 times one: decide the design of one shared capture                                                                            | Three viewers cost under 1.3 times one; each keeps its own permission and quality                                               | L      |
| 8   | Graphics card pipeline            | Partly built                         | Use the baseline to find what is worth changing                                                                                                                  | Fewer copies and a safe fallback, shown by numbers                                                                              | M      |
| 9   | Network process review            | Built, off by default                | Security review                                                                                                                                                  | Reviewed by somebody who did not write it; also the 0097 worker; then on                                                        | M      |
| 10  | Input on real devices             | Tested by program                    | Run the input matrix in [testing](testing.md)                                                                                                                    | Every row passes on a real PC and phone                                                                                         | S      |

Install, update, rollback and removal count as P0 as well: once on a real PC, with nothing of Beacon left after removal and a restart,
and the website saying pending, done or unknown truthfully.

## P1: daily use

| #   | Work                                                | Status                                                                                                                                                      | Next step                                                                          |
| --- | --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| 1   | Files, Terminal and Health without the picture      | Built: [0104](decisions/0104-files-and-terminal-without-the-picture.md)                                                                                     | A slow real line                                                                   |
| 2   | Health and power                                    | 357, live; asleep and off said apart: [0105](decisions/0105-asleep-off-or-lost.md)                                                                          | Sleep, fast startup and temperature on a real PC                                   |
| 3   | Answer a computer's prompts from the phone          | Windows' prompts, programs' questions and people who ask to connect: [0103](decisions/0103-answer-a-windows-prompt-from-the-phone.md)                       | A real phone                                                                       |
| 4   | Alerts: finished transfer, back online, quiet hours | Built: offline, back and quiet hours on a phone ([0094](decisions/0094-alerts-on-a-phone.md)), a finished list of files in the browser                      | A real phone and a real browser in the background                                  |
| 5   | Local-only access at home                           | Built for Windows computers: [0109](decisions/0109-own-network-only.md)                                                                                     | A real home network, and a phone on mobile data                                    |
| 6   | Switching between devices, last view kept           | Built: one question, then the open one ends and the other opens; scale, touch and displays as last left                                                     | Two real devices; sound is off at first                                            |
| 7   | Family support: pointer and drawing                 | Built for Windows computers: [0108](decisions/0108-pointing-and-drawing.md)                                                                                 | A real support session                                                             |
| 8   | Travel mode                                         | Built: less data on a limited line for the owner's Windows computers ([0110](decisions/0110-less-data.md)); reconnecting and files that carry on were there | A real phone on mobile data                                                        |
| 9   | Virtual display; a window for each monitor (now G3) | Not started                                                                                                                                                 | Check drivers and signing first                                                    |
| 10  | Game controllers, keyboard shortcuts                | Decided: shortcuts work in full screen; no controllers without a driver ([0111](decisions/0111-game-controllers.md))                                        | Together with 9                                                                    |
| 11  | Crash reports from the phone                        | 354, live, off until switched on                                                                                                                            | A crash from a real phone, seen in the console                                     |
| 12  | Save to Google Drive                                | 355, live, switched off                                                                                                                                     | One real save, then switch it on                                                   |
| 13  | Administrator prompts for a person you allow        | Decided December 28: [0097](decisions/0097-administrator-prompts-for-a-person-you-allow.md) with its limits                                                 | Built and off. On only after the independent security review of the sign-in worker |

### Adding a computer and helping somebody

The owner's ideas of December 29.

| #   | Work                                                                            | What exists                                                                                                                                                                                                          | What is missing                |
| --- | ------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------ |
| 14  | "Add to my account" with one click, no code, on a PC whose browser is signed in | Built: the app opens the page, which asks to add that computer by name ([0074](decisions/0074-setup-in-one-go.md))                                                                                                   | A real PC                      |
| 15  | An installer from the account that adds the computer, once and within minutes   | Built: [0107](decisions/0107-an-installer-that-adds-the-computer.md)                                                                                                                                                 | A real PC                      |
| 16  | Support by link, with the person's code to compare on the helper's screen       | Built: [0106](decisions/0106-a-note-after-support.md)                                                                                                                                                                | A real support session         |
| 17  | A new browser or phone approved once from a device already trusted              | Built for the owner's computers ([0078](decisions/0078-approve-each-browser.md)) and for everybody let in without asking, on Windows and Android ([0112](decisions/0112-without-asking-only-for-a-known-browser.md)) | A check on a real PC and phone |
| 18  | A short note to the person after a support session                              | Built: [0106](decisions/0106-a-note-after-support.md), on their computer only                                                                                                                                        | A real support session         |

## Then: close the gaps to other products

From the owner's competitive roadmap. What it lists that is already built stays in the tables above. These rows start after the P0 work that needs no real device;
the P0 work that does need one runs whenever the owner has time.

| #   | Work and what it gives                                                                                                        | Status                                                                   | Depends on, and risk                                                                                                                                                                                                              | Done when                                                                                                                                                                         | Platforms                    | Effort |
| --- | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- | ------ |
| G1  | **Access at home without the internet.** Your devices still find and open each other when the line or Beacon's server is down | New. 0109 is not this: signing in and finding each other need the server | A web page from the internet may not open an unprotected connection to a home address, so the viewer has to be Beacon's own app. A design with its rules for trust comes first. High risk: trust without a server that can say no | Internet off: a known phone opens the PC, sends a file, disconnects. An unknown one is refused. Trust ends after a set time; a removal counts once online again                   | Windows, Android; then Linux | L      |
| G2  | **One capture for several viewers**                                                                                           | P0 7 and 8                                                               | Real numbers first; each viewer keeps its own permission, quality and end                                                                                                                                                         | Three viewers under 1.3 times one, still and moving                                                                                                                               | Windows                      | L      |
| G3  | **Monitors in windows of their own**, mixed scales, plugging in and out                                                       | Planned, was P1 9                                                        | Free of drivers. A virtual display needs a signed driver: deferred unless a free, trusted one exists                                                                                                                              | Two monitors in two windows survive a reconnect with one driver; the pointer is right on mixed scales                                                                             | Browser, Windows             | M      |
| G4  | **Your own server, proven**                                                                                                   | Virtual: a whole run in the lab ([result](testing.md#latest-results))    | A server on the internet with a real domain and certificate. A rented one costs money and waits                                                                                                                                   | Clean install, first account, a computer, a direct and a relayed session, backup, restore, a failed update that leaves the old one running. No default password, no open database | Server                       | M      |
| G5  | **Linux, SSH and VNC on real targets**                                                                                        | Linux in 384; SSH and VNC merged; all virtual                            | An own Linux PC or Raspberry Pi. Wayland after X11                                                                                                                                                                                | A login by SSH with the server's key checked; a VNC server people really use; a Linux desktop somebody works on                                                                   | Linux                        | M      |
| G6  | **RDP in the page**                                                                                                           | Planned, last                                                            | Its encryption would end on the computer, through a maintained free part. High risk                                                                                                                                               | Network Level Authentication, the server's identity checked, no saved password, no open port                                                                                      | Windows                      | L      |

## Then: useful without the desktop

The clearest difference to other products. They extend health, files, alerts and tunnels; no second control centre.

| #   | Work and what it gives                                                                                                                                    | Status                                                                                            | Depends on, and risk                                                                                             | Done when                                                                                                                           | Platforms               | Effort |
| --- | --------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- | ----------------------- | ------ |
| U1  | **Why is it gone, and what can I do?** Last seen facts with their time, what is known and what is not, and only the action that can help                  | Partly: asleep and off (0105), troubleshooting rules (382), wake (0042)                           | None. Low risk: a guess must never look like a finding                                                           | Asleep, unplugged, app crashed, restarting and unknown each say the right thing on the virtual PC; an action says whether it worked | All                     | S      |
| U2  | **From one device to another.** Choose a file at home and a place on another device, from the phone; the bytes do not pass the phone or lie on the server | New: a computer can only be reached today, not reach another                                      | G1 needs the same part. Medium risk: each side allows only this copy                                             | Equal SHA-256 after a cut; full disk, conflict and Cancel; the phone may close                                                      | Windows, Android, Linux | L      |
| U3  | **Start it, leave, get told.**                                                                                                                            | Files finish with a word only while the page is open                                              | U2: the devices do the work, not the page. No commands on a timetable                                            | The result comes from the device that did it; a removed permission stops it; it runs out by itself                                  | As U2                   | M      |
| U4  | **Go on where you were**, on another device                                                                                                               | Scale, touch and displays are kept per browser; switching devices (P1 6)                          | Kept on the server only as names of tools and displays: no clipboard, no file names, no access                   | Phone to PC opens the same tool and display; one driver; a removed browser gets nothing                                             | Browser                 | M      |
| U5  | **Open a private page from the phone**, such as a router or a preview                                                                                     | Tunnels work from a Windows PC with the app; bookmarks exist for SSH and VNC, kept in the browser | On a phone the Android app has to open the port on the phone itself. Low risk: same rules as 0082                | An own test page opens on the phone, ends with the session, is in the log without its address                                       | Android, Windows        | M      |
| U6  | **Repair without the desktop.** See what fills the disk or which service stopped, then one named fix                                                      | Health shows numbers (0102)                                                                       | First only reading. Each fix is a fixed, named action asked for on the spot; no scripts, no administrator rights | One real cause found and fixed from a phone, with the result written down                                                           | Windows                 | M      |

## Later: support and a home lab

Only when somebody really uses them.

| #   | Work                                                                                                                               | Builds on                                                     | Effort |
| --- | ---------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | ------ |
| L1  | A support case: what it was about, how it ended, an own ticket number. The note stays on the person's computer unless they send it | [0106](decisions/0106-a-note-after-support.md), chat, drawing | M      |
| L2  | Hand over to a second helper: the person is told and agrees, the first one loses control, nothing is widened                       | Teams, permissions per tool, one driver                       | M      |
| L3  | A list of people waiting, roles and ready-made permissions for a small team                                                        | Teams                                                         | M      |
| L4  | PCs, servers and devices with SSH or VNC in one list, each showing only what it can do                                             | Own bookmarks; no search through other people's networks      | M      |
| L5  | Many computers at once                                                                                                             | After one computer's install, update and removal are _Real_   | L      |

## The next three pull requests

1. **Recovery and files under stress (P0 2 and 3).** Cuts of 5, 30 and 90 s; 1 GB with a cut; conflict, full disk, empty file, Cancel; old access after a
   removal. On the virtual PC and phone, with repairs and tests for what fails, and one short sheet for the same run on the owner's devices.
2. **Why is it gone, and what can I do (U1).** The five cases above, each made on purpose on the virtual PC.
3. **Your own server, proven (G4).** Done in the lab: set up, account, computer, direct and relayed session, update, restore and three kinds of failed update.

After them a design for G1, because U2 needs the same part. No paid or risky part in any of the three.

## P2: the free items ordered on December 29

Researched December 29: [what each takes and costs](research/p2-options.md). The owner then ordered what is free, without Mac and
iPhone:

| #   | Work                                | Status                                                                                                               | Next step                                                                                                                                       |
| --- | ----------------------------------- | -------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Troubleshooting helper, fixed rules | Built: one line that says what is wrong and what to do, for a device that is away, a weak line and a lost connection | Two real networks                                                                                                                               |
| 2   | SSH in the page                     | Built with the computer's own client: [0113](decisions/0113-ssh-with-the-computers-own-client.md)                    | A real device with a login                                                                                                                      |
| 3   | VNC, then RDP, in the page          | VNC built: [0114](decisions/0114-vnc-in-the-page.md)                                                                 | A real VNC device. RDP: its encryption would have to end on the computer; Remote Desktop runs there already, on its desktop or through a tunnel |
| 4   | Linux computers                     | Built for X11 desktops, always asking: [0115](decisions/0115-linux-computers.md)                                     | A real Linux PC with its own desktop; then Wayland                                                                                              |
| 5   | Self-hosting                        | Repaired and run whole on a clean lab system                                                                         | A server on the internet, see G4                                                                                                                |

Not ordered: macOS, iPhone and iPad; a KVM device or Intel AMT; USB, smart cards and serial ports, and a publicly trusted certificate, which cost
money; an AI on top of the troubleshooting rules; more for small teams; separate desktops for several people.

## Decisions already made

- Every release ships every app from one commit: website, Windows, Android and Linux. There are no users yet, so nothing is kept
  for older versions.
- No unexpected costs: free push, opt-in crash reports and the standard tier of Google Drive only. No Analytics, no paid
  monitoring ([0100](decisions/0100-no-google-performance-monitoring.md)). No media is stored on the server.
- Screens say only what a person needs. What is shared, what is lost and what cannot be undone is always said.
- A terminal and a tunnel come after the one-time approval of each new browser or phone.
- Closing the Windows window sends it to the tray; Quit is in the tray menu.
- Removing a computer works while it is offline, by the server's signed order only.
- A major redesign starts with three different directions to choose from.

## For whoever continues

- Work in a branch from `origin/main`; draft pull request; five checks (control-plane, native, linux, android, security); merge.
- Website and server first, then the installers and the Android app, the manifest last; then a dated record at the top of
  [deployment.md](deployment.md).
- When a feature is proven or changes, change its row in [features.md](features.md). There is no second list.
- Never type the owner's PIN or password, and never act in their Windows session.
- `ws` is pinned to 8.23.0 in `pnpm-workspace.yaml`: 8.23.1 failed four backend WebSocket tests.
