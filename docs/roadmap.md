# Beacon Remote roadmap

Updated December 30, 2026, from the owner's product brief and competitive roadmap of that day. This is the one current plan. What exists and how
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

Everything merged up to 409 is live since December 30 ([deployment](deployment.md)); a picture no larger than it is shown, and the repairs from the lab laptop and a tablet, came last. Saving to Google Drive is on since the owner's first real save that evening. Off: administrator prompts for another
person (0097) and the separate network process (0069) until an independent security review. Crash reports (354) are off until a person switches them on.

Since December 30 a second real Windows computer, the lab laptop, runs the live release and the builds after it ([results](testing.md#latest-results)). It found six faults no
virtual computer had shown; they are repaired and live. A real tablet as a host passed its first round the same day. Phones on mobile data and waking by push, several monitors, NVIDIA and AMD cards, a pen and a real home router are still unproven. That stays the largest gap.

## What the owner does

| What                                                                                       | Why                                                        |
| ------------------------------------------------------------------------------------------ | ---------------------------------------------------------- |
| On the PC: Go online, let it uninstall, install the new release, approve it in the browser | It was removed from the account on December 28             |
| One session with a real phone: wake-up, Copy text, a crash report, losing Wi-Fi            | Accepts 354 and 359                                        |
| One real session with monitors, camera, sound, touch and sleep                             | Nothing in the live release is proven on a physical device |
| Look at the emails in Gmail and Outlook                                                    | Accepts the emails                                         |

## P0: working remote access

In this order. Effort: S up to a day, M a few days, L more.

| #   | Work                              | Status                                                           | Next step                                                                                                                                                        | Done when                                                                                                                       | Effort |
| --- | --------------------------------- | ---------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ------ |
| 1   | Stay online                       | 361 and 367, live                                                | Every program of an installed app came back after a crash on the virtual PC; next, days on a real one                                                            | One broken answer or a crash never leaves a computer offline; a real PC back after sleep, restart and sign-out                  | S      |
| 2   | Take over after a lost connection | 359, live                                                        | An unlock lost once on a busy computer: changed, then 5 of 5 right after a cut on the virtual PC. Next, Wi-Fi to mobile, sleep and browser crash on real devices | After 5, 30 and 90 s without a line: back, or a clear end; one driver, no key left down, no old access alive                    | M      |
| 3   | Files that always arrive          | 360 and 368, live                                                | Carries on after a lost connection on a virtual PC, phone and Linux; 1 GB with cuts of 5, 30 and 90 s on Linux and Windows. Next, real ones                      | 1 GB between a real PC and phone, cut in the middle, equal SHA-256; conflict, full disk, empty file and Cancel leave no rubbish | S      |
| 4   | A new baseline                    | Virtual PC measured, also with three; lab laptop with one        | [Numbers](testing.md#latest-results). Next, a real PC                                                                                                            | Median and p95 for first picture, keystroke, reconnect, CPU, memory and bit rate; one viewer and three                          | M      |
| 5   | Adaptive picture                  | Works on a weak direct line, virtual                             | A full line is seen within a second and the picture waits for it. Next, a real weak line                                                                         | At 1 Mbit/s with 5 % loss the picture stays and input answers within a second                                                   | M      |
| 6   | Connection details                | Complete on the virtual PC and phone                             | It was missing in the viewer for Windows computers; now there under More, Details. Next, a real session                                                          | Route, delay, bit rate, loss, frames, decode time, last reconnect                                                               | S      |
| 7   | One picture for several viewers   | Built: [0116](decisions/0116-one-picture-for-several-viewers.md) | Three cost 1.1 to 1.25 times one at 720p on the virtual PC (2.4 before), about 1.9 at 540p. Next, a real PC with a graphics card                                 | Three viewers cost under 1.3 times one; each keeps its own permission and quality                                               | L      |
| 8   | Graphics card pipeline            | Partly built                                                     | The picture is no larger than it is shown ([0125](decisions/0125-no-larger-than-it-is-shown.md)): 60 ms instead of 113 on the lab laptop. Next, NVIDIA and AMD   | Fewer copies and a safe fallback, shown by numbers                                                                              | M      |
| 9   | Network process review            | Built, off by default                                            | Security review                                                                                                                                                  | Reviewed by somebody who did not write it; also the 0097 worker; then on                                                        | M      |
| 10  | Input on real devices             | Tested by program                                                | Run the input matrix in [testing](testing.md)                                                                                                                    | Every row passes on a real PC and phone                                                                                         | S      |

Install, update, rollback and removal count as P0 as well: once on a real PC, with nothing of Beacon left after removal and a restart,
and the website saying pending, done or unknown truthfully.

## P1: daily use

| #   | Work                                                | Status                                                                                                                                                      | Next step                                                                                                                                                         |
| --- | --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Files, Terminal and Health without the picture      | Built: [0104](decisions/0104-files-and-terminal-without-the-picture.md)                                                                                     | A slow real line                                                                                                                                                  |
| 2   | Health and power                                    | 357, live; asleep and off said apart: [0105](decisions/0105-asleep-off-or-lost.md)                                                                          | Fast startup and temperature on a real PC. Decided: stay reachable while plugged in ([0127](decisions/0127-reachable-while-plugged-in.md)), server and page built |
| 3   | Answer a computer's prompts from the phone          | Windows' prompts, programs' questions and people who ask to connect: [0103](decisions/0103-answer-a-windows-prompt-from-the-phone.md)                       | A real phone                                                                                                                                                      |
| 4   | Alerts: finished transfer, back online, quiet hours | Built: offline, back and quiet hours on a phone ([0094](decisions/0094-alerts-on-a-phone.md)), a finished list of files in the browser                      | A real phone and a real browser in the background                                                                                                                 |
| 5   | Local-only access at home                           | Built for Windows computers: [0109](decisions/0109-own-network-only.md)                                                                                     | A real home network, and a phone on mobile data                                                                                                                   |
| 6   | Switching between devices, last view kept           | Built: one question, then the open one ends and the other opens; scale, touch and displays as last left                                                     | Two real devices; sound is off at first                                                                                                                           |
| 7   | Family support: pointer and drawing                 | Built for Windows computers: [0108](decisions/0108-pointing-and-drawing.md)                                                                                 | A real support session                                                                                                                                            |
| 8   | Travel mode                                         | Built: less data on a limited line for the owner's Windows computers ([0110](decisions/0110-less-data.md)); reconnecting and files that carry on were there | A real phone on mobile data                                                                                                                                       |
| 9   | Virtual display; a window for each monitor (now G3) | A window each: built ([0122](decisions/0122-a-window-for-each-monitor.md)). Virtual display: not started                                                    | Check drivers and signing first                                                                                                                                   |
| 10  | Game controllers, keyboard shortcuts                | Decided: shortcuts work in full screen; no controllers without a driver ([0111](decisions/0111-game-controllers.md))                                        | Together with 9                                                                                                                                                   |
| 11  | Crash reports from the phone                        | 354, live, off until switched on                                                                                                                            | A crash from a real phone, seen in the console                                                                                                                    |
| 12  | Save to Google Drive                                | 355, live and on since December 29, after a real save                                                                                                       | A real folder and a large file                                                                                                                                    |
| 13  | Administrator prompts for a person you allow        | Decided December 28: [0097](decisions/0097-administrator-prompts-for-a-person-you-allow.md) with its limits                                                 | Built and off. On only after the independent security review of the sign-in worker                                                                                |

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

| #   | Work and what it gives                                                                                                        | Status                                                                                                                     | Depends on, and risk                                                                                                                                                                                                              | Done when                                                                                                                                                                         | Platforms                    | Effort |
| --- | ----------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- | ------ |
| G1  | **Access at home without the internet.** Your devices still find and open each other when the line or Beacon's server is down | Designed: [0119](decisions/0119-devices-that-reach-each-other.md). Waits for the security review                           | A web page from the internet may not open an unprotected connection to a home address, so the viewer has to be Beacon's own app. A design with its rules for trust comes first. High risk: trust without a server that can say no | Internet off: a known phone opens the PC, sends a file, disconnects. An unknown one is refused. Trust ends after a set time; a removal counts once online again                   | Windows, Android; then Linux | L      |
| G2  | **One capture for several viewers**                                                                                           | P0 7 and 8                                                                                                                 | Real numbers first; each viewer keeps its own permission, quality and end                                                                                                                                                         | Three viewers under 1.3 times one, still and moving                                                                                                                               | Windows                      | L      |
| G3  | **Monitors in windows of their own**, mixed scales, plugging in and out                                                       | Windows for the displays there are: built ([0122](decisions/0122-a-window-for-each-monitor.md)); real monitors to be tried | A virtual display needs a signed driver: deferred unless a free, trusted one exists                                                                                                                                               | Two monitors in two windows survive a reconnect with one driver; the pointer is right on mixed scales                                                                             | Browser, Windows             | M      |
| G4  | **Your own server, proven**                                                                                                   | Virtual: a whole run in the lab ([result](testing.md#latest-results))                                                      | A server on the internet with a real domain and certificate. A rented one costs money and waits                                                                                                                                   | Clean install, first account, a computer, a direct and a relayed session, backup, restore, a failed update that leaves the old one running. No default password, no open database | Server                       | M      |
| G5  | **Linux, SSH and VNC on real targets**                                                                                        | Live, all proven on virtual ones only                                                                                      | An own Linux PC or Raspberry Pi. Wayland after X11                                                                                                                                                                                | A login by SSH with the server's key checked; a VNC server people really use; a Linux desktop somebody works on                                                                   | Linux                        | M      |
| G6  | **RDP in the page**                                                                                                           | Planned, last                                                                                                              | Its encryption would end on the computer, through a maintained free part. High risk                                                                                                                                               | Network Level Authentication, the server's identity checked, no saved password, no open port                                                                                      | Windows                      | L      |

## Then: useful without the desktop

The clearest difference to other products. They extend health, files, alerts and tunnels; no second control centre.

| #   | Work and what it gives                                                                                                                                    | Status                                                                                                                                                                                                                                                   | Depends on, and risk                                                                                             | Done when                                                                                                                           | Platforms               | Effort |
| --- | --------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- | ----------------------- | ------ |
| U1  | **Why is it gone, and what can I do?** Last seen facts with their time, what is known and what is not, and only the action that can help                  | First step built ([0117](decisions/0117-why-a-computer-is-gone.md)): since when, how it went, its network, the changes of a week. A computer there can be asked to look ([0128](decisions/0128-a-neighbour-that-looks.md)), built, not yet real          | None. Low risk: a guess must never look like a finding                                                           | Asleep, unplugged, app crashed, restarting and unknown each say the right thing on the virtual PC; an action says whether it worked | All                     | S      |
| U2  | **From one device to another.** Choose a file at home and a place on another device, from the phone; the bytes do not pass the phone or lie on the server | Windows and Linux built ([0119](decisions/0119-devices-that-reach-each-other.md)): files and whole folders, on Windows also into a folder chosen there. Android receives                                                                                 | G1 needs the same part. Medium risk: each side allows only this copy                                             | Equal SHA-256 after a cut; full disk, conflict and Cancel; the phone may close                                                      | Windows, Android, Linux | L      |
| U3  | **Start it, leave, get told.**                                                                                                                            | Built for copies between devices: the bell and the phone hear how they ended. A terminal can now be left to finish its work ([0080](decisions/0080-a-terminal-on-the-owners-connection.md), item 9): server and page built, the Windows side in progress | U2: the devices do the work, not the page. No commands on a timetable                                            | The result comes from the device that did it; a removed permission stops it; it runs out by itself                                  | As U2                   | M      |
| U4  | **Go on where you were**, on another device                                                                                                               | Built ([0120](decisions/0120-go-on-on-another-device.md)), tried with two browsers and the virtual PC                                                                                                                                                    | Kept on the server only as names of tools and displays: no clipboard, no file names, no access                   | Phone to PC opens the same tool and display; one driver; a removed browser gets nothing                                             | Browser                 | M      |
| U5  | **Open a private page from the phone**, such as a router or a preview                                                                                     | Built on Android ([0082](decisions/0082-a-tunnel-to-a-port.md)): the phone app opens the port and shows its page over the browser                                                                                                                        | On a phone the Android app has to open the port on the phone itself. Low risk: same rules as 0082                | An own test page opens on the phone, ends with the session, is in the log without its address                                       | Android, Windows        | M      |
| U6  | **Repair without the desktop.** See what fills the disk or which service stopped, then one named fix                                                      | Reading ([0118](decisions/0118-check-for-what-is-wrong.md)) and three fixes ([0121](decisions/0121-fix-what-the-check-found.md)) are built                                                                                                               | First only reading. Each fix is a fixed, named action asked for on the spot; no scripts, no administrator rights | One real cause found and fixed from a phone, with the result written down                                                           | Windows                 | M      |

## The five opportunities, in detail

Asked for by the owner on December 29, checked against the code and the decisions that day. They are the rows G1, U1, U2, U4 and U6 above, not a second list. **The
owner gave the go-ahead for all five on December 29, after the release.** The first steps of U1 and U6 are live; G1's design still goes to the security review before any code. All are free: no service, subscription or hardware to buy.

**Order:** U1, U6 (reading only), then one design for G1 and U2 together, U2, U4, G1. The first two are small and use what is there. G1 and U2 need the same new
part, a Beacon app that opens a connection itself; U4 gains most once transfers no longer depend on a page.

### U1: Recovery when a device cannot be reached

- **For whom:** the home PC does not answer from the hotel. Is it asleep, without power, or is only the app gone? Can anything be done from here?
- **There today:** asleep and off as the computer's own last word ([0105](decisions/0105-asleep-off-or-lost.md)), the last seen time, advice by fixed rules (382), waking
  through another own computer in the same network ([0042](decisions/0042-wake-on-lan.md)), every program coming back after a crash, health numbers
  ([0101](decisions/0101-how-a-computer-is-doing.md)).
- **Built December 29** ([0117](decisions/0117-why-a-computer-is-gone.md)): the changes of a week, a dead app told from a dead computer, and whether its network went too. On the virtual PC: lost
  network, app closed, restart. **Built January 1** ([0128](decisions/0128-a-neighbour-that-looks.md)): another own computer there, allowed in its tray, says whether the
  gone one still answers on that network. **Missing:** real devices.
- **How:** a short timeline of changes (online, asleep, off, restarted, drive low), kept a few days on the server, seen by the owner only and deleted with the
  computer; this amends 0101. A second step lets an own computer in the same network, allowed for this on the spot, answer one question: does that one
  device answer in the network? No search for other devices, no address sent to the server, no command to the device.
- **Risk:** low. A guess that reads like a fact would be the harm. What is not known is called unknown, and "recovered" appears only once the device itself has reported.
- **Done when:** asleep, unplugged, app crashed, restarting and unknown each say the right thing; a wake says whether the device came. **Real devices:** a PC with Ethernet
  and one with Wi-Fi, sleep and fast startup, a pulled plug, a router switched off, a second own computer at home.
- **Effort** S for the timeline and the five cases, M with the neighbour. **Priority** first.

### U6: Find and fix a fault without the desktop

- **For whom:** "the PC is slow", "the printer is gone", "no internet in the study", answered from a phone in a minute.
- **There today:** processor, memory, drives and graphics temperature (0101), files and a terminal without the picture
  ([0104](decisions/0104-files-and-terminal-without-the-picture.md)), power, and advice about the connection itself (382). The owner can already do everything by
  hand in the terminal ([0080](decisions/0080-a-terminal-on-the-owners-connection.md)).
- **Built December 29** ([0118](decisions/0118-check-for-what-is-wrong.md)): drives and what fills them, services, crashes, load, router and name servers, the printer, pending restarts.
  Three fixes with a button ([0121](decisions/0121-fix-what-the-check-found.md)): recycle bin, temporary files, close a program. **Missing:** real devices.
- **How:** one "Check" beside Files and Terminal, over the connection that is already approved; the server gets none of it. The computer reads Windows' own
  sources (service list, event log, drive state, address, name lookup, router) and sends findings, not logs: what is wrong, why it matters, what helps. Then a short
  fixed list of actions, each asked for on the spot and written down. What needs an administrator, such as restarting a service, stays with Windows' own prompt
  or waits for 0097 after its review.
- **Risk:** medium. Event logs and folder names are private: only what a finding needs is sent, and nothing is kept. No scripts and no free commands.
- **Done when:** a full drive, a stopped service, a program that keeps crashing and a wrong name server, each made on purpose, are found and explained, and nothing is
  reported on a healthy computer; one of them is fixed from a phone with the result shown. **Real devices:** an old and a new PC, as drive state and crash records
  differ; a virtual one has neither.
- **Effort** M for reading, M for the actions. **Priority** second.

### U2: Files straight from one computer to another

- **Built December 29 on Windows** ([0119](decisions/0119-devices-that-reach-each-other.md)). Between two installations on the virtual PC: a folder of 403 files and 1.1 GB
  arrived with equal checksums and dates, also with the app stopped on each side halfway; a full disk, the same name and Cancel left no rubbish. Since December 30 also
  with Linux, both ways and over the relay, and into a folder chosen there on Windows. Android receives since December 30. **Missing:** two real computers in two networks, a real phone, sending
  from Android.
- **For whom:** move the holiday pictures from the desktop to the laptop, started from the phone, which then goes back into the pocket.
- **There today:** files between a computer and the page, both ways, that carry on after a cut and are checked by SHA-256. Between two computers they
  pass through the browser, twice.
- **Missing:** a computer can only be reached, never reach another. That is the new part.
- **How:** the owner picks the file and the place in the existing file view. The server passes both computers one order for this one copy: which file, which
  folder, until when. Each checks the other's key ([0061](decisions/0061-peer-authentication-above-signaling.md)), and both have to be allowed for it at the computer. The
  bytes go directly; if there is no direct way, through the relay within its limits, and the page says so. Never stored on the server. The present way of cutting files
  into parts and carrying on is used again.
- **Risk:** medium. A new outgoing right on every computer: it holds for this copy only, runs out by itself, ends when a computer is removed and is off until allowed.
- **Done when:** 1 GB arrives with an equal SHA-256 after a cut and after a restart of either side; full disk, same name and Cancel leave no rubbish; the phone may be
  closed; a foreign computer or a changed order is refused. **Real devices:** two PCs at home, then in two networks with direct and relayed lines, and an Android phone
  as one end.
- **Effort** L. **Priority** third, after the design.

### U4: Go on where you were, on another device

- **Built December 29** ([0120](decisions/0120-go-on-on-another-device.md)). One thing differs from the plan below: the first device ends before the second has its
  picture, because a computer serves one connection of its owner at a time. **Missing:** a real phone and PC.
- **For whom:** begin on the phone in the train and go on at the desk without looking for the window again.
- **There today:** one driver at a time and the owner may take over ([0076](decisions/0076-several-people-on-one-computer.md)); the same browser comes back to its connection
  after a cut; switching between computers in one step; scale, touch and displays remembered in each browser.
- **Missing:** a second device does not know what the first one had open, and a transfer ends with its page.
- **How:** "Go on here" on the other device, which must be signed in and approved for that computer itself ([0078](decisions/0078-approve-each-browser.md)). It makes a
  connection of its own; nothing secret is passed on. Once its picture is there, control moves and the first one ends. Only the names of the open tool and display
  are handed over. A terminal ends with its connection by decision (0080), so a new one opens unless that is changed. A file from the first device's own disk cannot go on without that device,
  and the page says so; copies between computers (U2) go on by themselves.
- **Risk:** low to medium. Never two drivers, no key left down, and an unapproved device gets the usual question instead of access.
- **Done when:** phone to PC and back open the same tool and display; at no moment two drivers; the old device can do nothing more; a removed or unapproved browser
  gets nothing. **Real devices:** a phone on mobile data and a PC browser, also with the phone locked halfway.
- **Effort** M. **Priority** fourth.

### G1: At home without the internet

- **For whom:** the line is down, or Beacon's server is, and the PC upstairs is still ten metres away.
- **There today:** connections that stay in the own network ([0109](decisions/0109-own-network-only.md)), device keys checked by both sides (0061, 0078). Sign-in and finding each other always need the server.
- **Missing:** everything without the server: finding, permission, and an app to look with. A page from the internet is not allowed to open an unprotected connection to
  a home address, so a browser alone cannot do it.
- **How:** the Windows and Android apps get a viewer with the website's own pages inside. While online, two devices that already know each other receive a signed
  permission with an end date. Offline they find each other by a call in the local network that names nobody, prove their keys and check that permission; then the same
  encrypted connection and the same question at the computer as always. Off until switched on at the computer.
- **Risk:** high. Without the server a removal cannot be heard. So the permission is short, the design states the longest time a removed device could still get in, and a
  computer that heard of the removal refuses at once and may tell others. A stolen phone is the case to design for. The design goes to the security review before any code.
- **Done when:** with the internet off a known phone opens the PC, controls it, sends a file and ends; an unknown, expired or removed one is refused; nothing is stored
  or sent later without being shown. **Real devices:** a phone and a PC on a home router with its internet cable pulled, the same with a guest network, and a PC that was
  off while the phone was removed.
- **Effort** L. **Priority** last of the five; its design comes before U2.

**Decisions to write or change when one starts:** 0101 (history), 0042 (a neighbour that looks), 0061 and 0078 (trust with an end date, and a computer that reaches another),
0068 (who opens a connection), 0109 (offline). None of them forbids the plan, and no two of the five need the same new decision except G1 and U2.

## Later: support and a home lab

Only when somebody really uses them.

| #   | Work                                                                                                                               | Builds on                                                     | Effort |
| --- | ---------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | ------ |
| L1  | A support case: what it was about, how it ended, an own ticket number. The note stays on the person's computer unless they send it | [0106](decisions/0106-a-note-after-support.md), chat, drawing | M      |
| L2  | Hand over to a second helper: the person is told and agrees, the first one loses control, nothing is widened                       | Teams, permissions per tool, one driver                       | M      |
| L3  | A list of people waiting, roles and ready-made permissions for a small team                                                        | Teams                                                         | M      |
| L4  | PCs, servers and devices with SSH or VNC in one list, each showing only what it can do                                             | Own bookmarks; no search through other people's networks      | M      |
| L5  | Many computers at once                                                                                                             | After one computer's install, update and removal are _Real_   | L      |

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
