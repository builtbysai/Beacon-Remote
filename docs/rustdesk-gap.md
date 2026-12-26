# Better than RustDesk: checklist

The owner's goal of December 25, 2026: close the gap with RustDesk and pass it, each piece checked on the test VM and
deployed as it lands. The owner's phone test waits until this list is done. A box is ticked only when the piece is live;
the note says how far it is.

## 1. Ways to sign in

- [ ] Passkey, emailed link, password of 8 characters with a leak check: built and tested, merged (pull request 300), not live
- [ ] Google: built; needs the owner's Google OAuth client before the button shows

## 2. Several people on one computer

One desktop, seen by everyone connected. One person drives at a time. No separate desktop for each person.

- [ ] Several sessions on one computer at once, each with its own identity check
- [ ] Roles set by the owner: view only, control, full access (files and administrator prompts)
- [ ] Ask for control, hand it over, take it back: built with unit and server tests; not run on the VM
- [ ] Who is connected, on the computer's sharing notice and in the viewer; the owner can remove anyone
- [ ] Capture and encode once for all viewers
- [ ] Every join, leave and change of driver in the activity log
- [ ] Relay limits sized for it

## 3. The rest of the gap

To be confirmed against RustDesk's current documentation before work starts.

- [ ] Address book: names, notes, tags and search across computers
- [ ] File transfer: both sides listed, folders, queue, resume
- [ ] Latency: 71 ms at the median on the test VM; the goal is 25 ms

## Rules

Consent, the visible sharing notice, Stop, revocation and a single driver stay as they are ([security](security.md)).
