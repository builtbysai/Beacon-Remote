# 0095: Nobody allows their own request

Status: accepted December 28, 2026.

## Why

Somebody let in with mouse and keyboard asked for files, and then pressed **Allow once** on the computer's own question
with the very mouse they had been given. The same path led to the access settings, the folder and printer pickers, and
on a phone to the Allow button in the notification. Seen on the test computer, not reported from use.

## Decision

- **Windows.** Every press and key of a connected person is marked as it enters Windows. The host window, the support
  window and the pickers drop marked presses before any button sees them. The window can still be moved aside or
  minimized. Letting go always passes, so nothing stays held.
- **Android.** While a question waits, the connected person's touches and typing are not carried out. Somebody let in
  by hand also cannot use Beacon Remote's own screens. Home, Back and Recents work, so they are never stuck there.
- **What was allowed is listed, and one button takes all of it back:** files, recording, the shared folder, printing, the
  clipboard and screen text.
- **The owner's own unattended connection** is not marked: nobody is at the computer, and the owner answers as if there.

## What this does not do

Control is control. Somebody who can use the whole desktop can start programs, and a program running as the same
Windows user can press buttons too. The question protects against being answered from afar in the ordinary way; it does
not make giving control to a stranger safe.
