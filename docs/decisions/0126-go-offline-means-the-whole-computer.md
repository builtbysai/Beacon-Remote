# 0126: "Go offline" means the whole computer

Status: accepted December 30, 2026.

## Problem

On a computer with unattended access, "Go offline" stopped only the app. The app then said "Stopped", but a running session went on
and a new one connected within three seconds, through the sign-in service. Somebody at the computer had every reason to believe that
nobody could connect.

## Decision

- "Go offline" holds for the app and the services. A running session ends as with Stop, and the viewer is told so. Nobody connects until
  "Go online" is chosen at the computer, or its Windows user signs out: then unattended access is back, as after a restart.
- The app writes a note in its own user's registry; the services, which that user cannot stop, read it twice a second or more. Windows
  keeps the note in memory only and drops it at sign-out. No administrator approval is needed, because the note only takes access away.
  If it cannot be read, it counts as set.
- With unattended access the app asks first: chosen from far away, it could not be undone from there.
- Locking the screen, an update or a crash of the app changes nothing: the computer stays offline.
- While offline the sign-in service asks the server once a minute whether the owner removed this computer, and nothing else. The status
  service goes on, so the site says to choose Go online.
- Turning unattended access off stays a separate, lasting choice on its own page.

This is what Android does already ([0091](0091-phone-push.md)): "Go offline" cannot be undone from outside.

## Checked on a real laptop, December 30, 2026

Both ways back, a locked screen, and a restarted and a crashed app: see [testing](../testing.md).

## Not done

Linux has no service of this kind: its app is all there is. Quitting the app is not "Go offline" and leaves unattended access on.
