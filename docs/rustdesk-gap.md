# Better than RustDesk: checklist

The owner's goal of December 25, 2026: close the gap with RustDesk and pass it, each piece checked on the test VM and
deployed as it lands. The owner's phone test waits until this list is done. A box is ticked only when the piece is live;
the note says how far it is.

## 1. Ways to sign in

- [x] Passkey, emailed link, password of 8 characters with a leak check: live in `39a0c80d`
- [ ] Google: the button is live; not ticked until a real sign-in has been completed

## 2. Several people on one computer

One desktop, seen by everyone connected. One person drives at a time. No separate desktop for each person.

VM run of December 25 (Windows build `f947dc0c`, server `bb6a6bd`): the owner and two guests connected for 227 seconds with
28 changes of driver and no dropped owner connection. Only the driver's typing arrived. The owner drove again within
7 seconds of the driver leaving. A guest could not remove anyone; the owner could. All three viewers were browsers on one
PC, on the lab network. The VM's processor was 38 to 100% busy, about 60% on average, with one capture per person.

- [ ] Several sessions on one computer at once, each with its own identity check
- [ ] Roles set by the owner: view only, control, full access (files and administrator prompts)
- [ ] Ask for control, hand it over, take it back: passed on the VM, not live yet
- [ ] Who is connected, on the computer's sharing notice and in the viewer; the owner can remove anyone
- [ ] Capture and encode once for all viewers
- [ ] Every join, leave and change of driver in the activity log: built and tested on the server, not live yet
- [ ] Relay limits sized for it

## 3. The rest of the gap

To be confirmed against RustDesk's current documentation before work starts.

- [ ] Address book: names, notes, tags and search across computers
- [ ] File transfer: both sides listed, folders, queue, resume
- [ ] Latency: 71 ms at the median on the test VM; the goal is 25 ms

## Rules

Consent, the visible sharing notice, Stop, revocation and a single driver stay as they are ([security](security.md)).
