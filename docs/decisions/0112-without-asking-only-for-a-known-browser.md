# 0112: "Without asking" only for a browser that was allowed here

Status: accepted December 29, 2026. Extends [0078](0078-approve-each-browser.md) to sessions of the user's own app on Windows and of the Android app.

## Problem

The sign-in service lets a browser in only when the computer itself approved it. The app beside it did not check: with "connect without
asking", or people let in without asking ([0027](0027-remembered-helpers-without-the-allow.md)), it took the server's word for who asks.
Someone in control of the server could have started a session with nobody asked. The session was visible and could be stopped, but on a
computer nobody sits at that is no help.

## Decision

- "Without asking" counts only for a browser that somebody at this computer allowed before. Every other one is asked about, once, as
  if the setting were off.
- The browser names its key when it asks for a session. Its answer carries a statement signed with that key over the session, the round, the
  computer's own nonce and the fingerprint of the connection. Without a prompt, no valid statement means no connection.
- After somebody pressed Allow and the browser proved its key, the computer remembers it, if "without asking" is on for that kind of person.
  It remembers the owner's browsers apart from other people's, and viewing apart from control.
- The list lies with the app's own secrets, for this Windows user only, and holds 32 browsers. The server never sees it and cannot add to it.
  Turning "without asking" off empties it, and so do removing the computer and adding it anew.
- A one-time support code is always asked about, as before.

## What it does not mean

- The name in the question still comes from the server. Who presses Allow for a name they do not expect lets that browser in.
- The website's own code comes from the server too, as said in 0078.
- A browser whose data was cleared is new again.

## Phones

The Android app follows the same rule. It lets only the owner in without asking, so it keeps only the owner's browsers, and only
those that were allowed to control. The administrator connection for a person
([0097](0097-administrator-prompts-for-a-person-you-allow.md)) has its own approval.
