# Better than RustDesk: checklist

The owner's goal of December 25, 2026: close the gap with RustDesk and pass it, each piece checked on the test VM and
deployed as it lands. The owner's phone test waits until this list is done. A box is ticked only when the piece is live;
the note says how far it is.

## 1. Ways to sign in

- [x] Passkey, emailed link, password of 8 characters with a leak check: live in `39a0c80d`
- [ ] Google: the button is live; not ticked until a real sign-in has been completed

## 2. Several people on one computer

One desktop, seen by everyone connected. One person drives at a time. No separate desktop for each person.

VM run of December 25 (Windows build `f947dc0c`, server `bb6a6bd`; repeated with 12 changes on the release build
`900a4900`): the owner and two guests connected for 227 seconds with
28 changes of driver and no dropped owner connection. Only the driver's typing arrived. The owner drove again within
7 seconds of the driver leaving. A guest could not remove anyone; the owner could. All three viewers were browsers on one
PC, on the lab network. The VM's processor was 38 to 100% busy, about 60% on average, with one capture per person.

- [ ] Several sessions on one computer at once, each with its own identity check
- [ ] Roles set by the owner: view only, control, full access (files and administrator prompts)
- [ ] Ask for control, hand it over, take it back: passed on the VM, not live yet
- [ ] Who is connected, on the computer's sharing notice and in the viewer; the owner can remove anyone
- [ ] Capture and encode once for all viewers
- [ ] Every join, leave and change of driver in the activity log: built and tested on the server, not live yet
- [ ] Relay limits sized for it. The settings allow 4 MB/s for each relay slot and 16 MB/s together, and coturn reserves the
      full amount, so by the settings only four slots fit; each person who cannot connect directly needs at least one.
      Proposed: 2 MB/s each with the same total, so eight fit and the shared server carries no more than now. Not tested;
      changing the live relay needs the owner's yes

## 3. The rest of the gap

Compared on December 25, 2026 with RustDesk's own pages: [settings](https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/),
[control roles](https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/control-role/),
[address book](https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/address-book/) and
[logs](https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/audit-logs/). Part of the settings page was read only as a
summary, and the macOS, Linux and web client pages were not read.

In the proposed order:

- [ ] Permissions per person, set by the owner: files, clipboard, sound, camera, printing, recording, restart (part of the
      roles in section 2; RustDesk has 13 such switches). Built and passed on the VM on December 26 (`65c0d813`,
      [0077](decisions/0077-permissions-per-person.md)): of two guests, the one limited to printing was offered only
      printing, in the approval window and in the viewer, and a changed limit disconnected only that guest. Covers files,
      shared folder, clipboard, sound, recording, printing and screen structure. Not live. Camera and restart have no
      switch per person yet
- [ ] Address book: notes, tags and favourites kept with the account, searched and filtered together with groups. Built and
      tried in the lab website on December 26; only the owner sees them. Not live. Shared address books: people see the
      computers shared with them, without the notes or tags
- [ ] File transfer: both sides listed, folders, queue. Built and passed on the VM on December 26 (Windows build
      `cbe1fbcf`): the owner and a guest each sent a folder with subfolders and saved one back, every checksum equal; a
      150 MB file was sent, and another cancelled without leaving a part behind. Not live. Empty files are not sent, losing
      the connection in the middle of a list is covered only by unit tests, and listing a folder of this
      device needs Chrome or Edge
- [ ] End an unattended connection after a chosen idle time. Built and passed on the VM on December 26 (Windows build
      `685424d8`): the owner picks 5, 15, 30 or 60 minutes, or never, for each computer; "Still there?" came a minute
      before, "Stay connected" kept it, and left alone it ended and did not reconnect. For the owner's own connection;
      other unattended ones keep their fixed 30 minutes. Not live
- [ ] Warnings in the activity log: repeated failed sign-ins and refused connections. Built and tried in the lab website on
      December 26: five wrong passwords within 15 minutes, or sign-in codes wrong until the account locks, are listed
      once per six hours at most, and a Warnings filter finds them with declined connections in the whole history. Not
      live. Nothing is sent by email
- [ ] A terminal on the computer without the desktop. Not started: the [roadmap](roadmap.md) records a decision against any
      terminal or general command surface, so it needs the owner's yes and its own decision record first
- [ ] A tunnel to a port on the computer or its network. It widens what a stolen account can reach, so it needs its own
      decision record and the owner's yes first
- [ ] Newer video codecs (H.265, AV1). Today: H.264. Needs a physical computer with a graphics card: the test VM has none
- [ ] Latency: 71 ms at the median on the test VM; the goal is 25 ms. About 38 ms of that is the VM's own screen
      ([0071](decisions/0071-latency-budget-and-direct-video.md)), so the next step is a physical computer

Already in Beacon Remote: sign-in codes from an app, text chat, sound, camera, printing, clipboard with files and images,
recording, privacy screen with local input blocked, restart, wake on the network, all monitors at once, automatic updates,
an Android computer. Not planned now: direct connection by address, macOS and Linux computers.

## Rules

Consent, the visible sharing notice, Stop, revocation and a single driver stay as they are ([security](security.md)).
