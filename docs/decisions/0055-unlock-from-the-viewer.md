# Unlock from the viewer

An unattended session ends when an Android phone locks (ADR 0036 and the unattended notes in ADR 0021). The owner
chose that a viewer's person may unlock the phone by typing the passcode in the viewer each time, with the passcode
never stored. This record sets how.

## Decision

- An owner setting, "Unlock from the viewer", off by default. While it is on, an unattended viewer may keep working
  while the phone is locked. Everything else about unattended access is unchanged: the owner turned it on, the account
  has trusted access, Pause and Stop stay visible.
- The phone's PIN screen is a secure window. Android returns a black picture for it, to the phone's own screenshot
  as well, so video of it cannot work and is not attempted. The viewer shows its own number pad instead.
- The pad sends one key at a time: a digit, Delete or Enter, and nothing else. The phone presses the matching key
  through the accessibility tree of its PIN screen, and only while the setting is on and the phone is locked. If the
  PIN screen is not showing, the phone swipes up once to bring it up.
- The passcode is never stored, never put in a text field, never logged, and never part of a retry. Only the outcome
  ("ok", "not locked", "off", "no keypad") is sent back. A wrong passcode is Android's own business: its attempt
  limits and delays apply unchanged.
- The agent that builds and tests this never presses passcode digits. Test tooling refuses digits unless the owner
  sets an explicit override for their own run.
- Android password and pattern locks are not covered: only the numeric PIN screen.

## Why

Without it, a locked phone is out of reach until someone walks up to it, which defeats an always-on phone. Doing the
unlocking through the viewer keeps the passcode with the person, and Android's lock keeps its meaning: the viewer is
the owner's own authenticated, trusted session, not a way around the lock.

## Checks

Pixel, 20 Nov 2026: with the setting on, an unattended session connected to the locked phone and showed the live lock
screen; a tap on the lock screen was delivered; the PIN screen showed as black in the phone's own screenshot and in
the viewer, and its keys (0-9, Delete, Enter) were readable in the accessibility tree. Pressing keys through the
viewer's pad is not yet confirmed on the device.

## December 28: one keypad, and a screen that wakes

The viewer drew a copy of the phone's PIN screen from its captions. On current Android the digits came without their
buttons, so nothing could be pressed. The phone now says only which lock it is and its own line ("Wrong PIN. Try
again."), and the viewer shows its own keypad, pattern or password field over the picture. The phone finds its keys by
their names, not their words, so its language does not matter.

Android darkens a lock screen after seconds and a dark screen sends no picture. While somebody controls the phone its
screen is kept on, two minutes after the last touch; a press turns a dark one on and does nothing else. The lock is
untouched.

Seen on the emulator (Android's own lock screen): a wrong and a right PIN, a pattern, a wrong and a right password.
Not tried: a maker's own lock screen, such as Samsung's.

## November 21 and December 31: one setting, unattended sessions only

Since 21 November there is no separate switch: unlocking from the viewer is part of "Connect without asking" and is on
exactly while that is on. It applies only to a session that connected without asking. A session somebody approved on
the phone never sees or uses the lock screen, and its pad gets "off". While the phone is locked, no live permission is
offered in any session, because the person holding a locked phone has not shown they are its owner. Lock screen steps
and the lock screen view stop while sharing is paused, and steps queued before a Pause are dropped.
