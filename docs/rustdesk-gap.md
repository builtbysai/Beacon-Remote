# Better than RustDesk: checklist

The owner's goal of December 25, 2026: close the gap with RustDesk and pass it, each piece checked on the test VM and
deployed as it lands. The owner's phone test waits until this list is done. A box is ticked only when the piece is live;
the note says how far it is.

## 1. Ways to sign in

- [x] Passkey, emailed link, password of 8 characters with a leak check: live in `39a0c80d`
- [ ] Google: the button is live; not ticked until a real sign-in has been completed

Everything ticked in sections 2 and 3 went live on December 26 in `70507b88`, with the Windows installer `2bc7d612`.

## 2. Several people on one computer

One desktop, seen by everyone connected. One person drives at a time. No separate desktop for each person.

VM run of December 25 (Windows build `f947dc0c`, server `bb6a6bd`; repeated with 12 changes on the release build
`900a4900`): the owner and two guests connected for 227 seconds with
28 changes of driver and no dropped owner connection. Only the driver's typing arrived. The owner drove again within
7 seconds of the driver leaving. A guest could not remove anyone; the owner could. All three viewers were browsers on one
PC, on the lab network. The VM's processor was 38 to 100% busy, about 60% on average, with one capture per person.

- [x] Several sessions on one computer at once, each with its own identity check
- [ ] Roles set by the owner: view only, control and the tools for each person are live. Full access, with administrator
      prompts, is designed and waits for the owner ([0097](decisions/0097-administrator-prompts-for-a-person-you-allow.md))
- [x] Ask for control, hand it over, take it back
- [x] Who is connected, on the computer's sharing notice and in the viewer; the owner can remove anyone
- [ ] Capture and encode once for all viewers
- [x] Every join, leave and change of driver in the activity log
- [x] Relay speed that adapts to how many devices are connected through the relay (owner, December 26). 40 relay slots
      instead of four; the total for the shared server stays as it is

## 3. The rest of the gap

Compared on December 25, 2026 with RustDesk's own pages: [settings](https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/),
[control roles](https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/control-role/),
[address book](https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/address-book/) and
[logs](https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/audit-logs/). Part of the settings page was read only as a
summary, and the macOS, Linux and web client pages were not read.

In the proposed order:

- [x] Permissions per person, set by the owner: files, clipboard, sound, camera, printing, recording, restart (part of the
      roles in section 2; RustDesk has 13 such switches). Built and passed on the VM on December 26 (`65c0d813`,
      [0077](decisions/0077-permissions-per-person.md)): of two guests, the one limited to printing was offered only
      printing, in the approval window and in the viewer, and a changed limit disconnected only that guest. Covers files,
      shared folder, clipboard, sound, recording, printing and screen structure, all live. Restart has its own switch, off unless
      chosen ([0083](decisions/0083-restart-by-a-person-you-allow.md)), live. The
      camera needs none: only the owner can bring one
- [x] Address book: notes, tags and favourites kept with the account, searched and filtered together with groups. Built and
      tried in the lab website on December 26; only the owner sees them. Shared address books: people see the
      computers shared with them, without the notes or tags
- [x] File transfer: both sides listed, folders, queue. Built and passed on the VM on December 26 (Windows build
      `cbe1fbcf`): the owner and a guest each sent a folder with subfolders and saved one back, every checksum equal; a
      150 MB file was sent, and another cancelled without leaving a part behind. Empty files are not sent, losing
      the connection in the middle of a list is covered only by unit tests, and listing a folder of this
      device needs Chrome or Edge
- [x] End an unattended connection after a chosen idle time. Built and passed on the VM on December 26 (Windows build
      `685424d8`): the owner picks 5, 15, 30 or 60 minutes, or never, for each computer; "Still there?" came a minute
      before, "Stay connected" kept it, and left alone it ended and did not reconnect. For the owner's own connection;
      other unattended ones keep their fixed 30 minutes
- [x] Warnings in the activity log: repeated failed sign-ins and refused connections. Built and tried in the lab website on
      December 26: five wrong passwords within 15 minutes, or sign-in codes wrong until the account locks, are listed
      once per six hours at most, and a Warnings filter finds them with declined connections in the whole history.
      Nothing is sent by email
- [x] One-time approval of each new browser or phone, so that the computer itself checks who connects
      ([0078](decisions/0078-approve-each-browser.md)). On the VM on December 26: a new browser got no picture until it was
      approved, a server that claimed the approval by itself was refused, and a removed browser stayed out
- [x] A terminal on the computer without the desktop ([0080](decisions/0080-a-terminal-on-the-owners-connection.md)). On
      the VM on December 26: PowerShell as the signed-in owner without administrator rights, Ctrl+C within 35 ms of an
      endless output, Unicode, paste, resize, phone width, exit and start again; one picture a second while hidden; it
      waits while the computer is locked; after eight dropped connections in a row it was back within 9 seconds
- [x] A tunnel to a port on the computer or its network ([0082](decisions/0082-a-tunnel-to-a-port.md)). On the VM on
      December 26: 40 MB each way and 20 connections at once came back identical, 6 ms round trip, the picture kept 21
      frames a second meanwhile; it came back after a dropped connection; a connection held through a 20-second lock
      lost nothing and new ones were refused; a page of another site was turned away. The browser's own question before
      it opens the app was not part of the test
- [ ] Newer video codecs (H.265, AV1). Today: H.264. Needs a physical computer with a graphics card: the test VM has none
- [ ] Latency: 71 ms at the median on the test VM; the goal is 25 ms. About 38 ms of that is the VM's own screen
      ([0071](decisions/0071-latency-budget-and-direct-video.md)), so the next step is a physical computer

Already in Beacon Remote: sign-in codes from an app, text chat, sound, camera, printing, clipboard with files and images,
recording, privacy screen with local input blocked, restart, wake on the network, all monitors at once, automatic updates,
an Android computer. Not planned now: direct connection by address, macOS and Linux computers.

## Rules

Consent, the visible sharing notice, Stop, revocation and a single driver stay as they are ([security](security.md)).
