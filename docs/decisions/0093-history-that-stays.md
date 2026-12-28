# 0093: A history that shows every connection

Status: accepted December 28, 2026.

## Problem

Sessions listed only connections somebody approved at the computer. A connection to one's own trusted computer runs on a
sign-in lease, and leases are authority: they go when the browser signs out. So the most common connection was never shown.

## Decision

- A table `connections` keeps who was connected to what, from when to when. It grants nothing and is never read for authority.
- The database fills it with triggers on `signin_leases`, so no way a lease ends can be missed. A reconnect within 30 seconds
  continues the same line. Approved sessions get their end time the same way.
- It goes with the device or the account and is part of the account export.
- The reset script still refuses unknown triggers; the four of this migration are named there.
- Stop on such a line uses the existing "Disconnect now", which ends every session on that device.
- A phone says that it is one with its presence, so the site can draw and name it as a phone.

## In the same change

- The password is changed in Settings, with the same proof as an export. It signs out the other browsers and is mailed.
- One other browser can be signed out by itself.
- Access without asking is one choice per line (Ask first, View, Control). From the website it only goes down.

## Not kept

The picture quality of a trusted connection, and lengths of approved sessions from before this change.
