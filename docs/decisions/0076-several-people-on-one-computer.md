# 0076: Several people on one computer

Status: accepted by the owner on December 25, 2026 ("Build the rust desk features with roles"). Being built; progress is
in the RustDesk comparison of that month.

## Decision

Everyone connected sees the same desktop and **one person drives**. The single controller stays; what changes is that
others may watch and that control can move between them. There is no separate desktop for each person: Windows on a desktop
computer allows one, and the ways around that break its licence.

- **The computer says how many** it can serve in its presence report. Silence means one, so phones and older installations
  behave as before.
- **The server keeps one driver**, under the computer's row lock and a unique index. The owner's unattended connection
  counts as the driver while it is open.
- **The computer enforces it too.** Input from a session that is not driving is refused there, whatever the page sends.
- **Moving control.** The driver can hand it over and the owner can take it at any time. Someone allowed to control may
  ask; with nobody driving they get it at once. Only a session whose own approval included control can drive.
- **Roles** extend teams ([0037](0037-teams.md)): _view only_, _control_, and _full access_ (files and administrator
  prompts). The computer's own settings remain the ceiling.
- **The owner can remove anyone.** Joining, leaving and each change of driver are in the owner's activity.

## Each extra person has their own helper process

They never connect to the sign-in worker, which runs as SYSTEM and can show the lock screen and administrator prompts. So a
viewer or a controller cannot see either, by construction, and a fault in one connection does not end the others. Each has
its own identity proof, consent and lease, unchanged.

The cost is a capture and an encode for each person. Encoding once for everyone is a later step, sized by measurements on
the test VM.
