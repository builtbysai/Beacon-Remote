# ADR 0086: A session survives a restart of the phone's app

- Status: Accepted (2026-12-27, ordered by the owner: "a permanent fix and no workarounds")

## Context

When the Android app was updated, crashed or was stopped by Android during a session, the website said "Connecting
video…" for up to two minutes. The server holds an unattended session that long so a phone can return after losing its
network. The new run of the app knew nothing of the session, and the server could not tell a restart from a lost network.

The same wait applied to Windows computers, whose app never returns to a session it lost.

## Decision

- The Android app signs a random identifier of its current run into every presence report (heartbeat v2, as Windows
  already does).
- When a report comes from a new run, the server offers it the sessions of the run before, if the phone's own policy
  approved them. The new run checks its own settings and accepts or refuses, exactly as for a new request. The viewer
  then takes its normal way back, so the picture returns with nobody pressing anything.
- Nothing else from the new run counts before it has accepted.
- After three hand-overs within a minute the session ends: an app that keeps failing on it must not be fed forever.
- A session a person allowed on the device is never handed over. That Allow ends with the run that asked for it.
  Since December 29, 2026 the same run may return to it after a lost network, within the same two minutes and with the
  same key: an Allow lasts until the session ends (the owner's decision). Nothing is captured or accepted meanwhile.
- Stop pressed without a network ends the session on the phone at once. The phone tells the server when the network is back.
- Just after starting, the app waits up to 100 seconds for Android to connect its control service instead of refusing.
- An app says whether it returns to a lost session (`reattaches`). Only those are waited for.
- Since December 29, 2026 a Windows or Linux computer returns too when it lost its own line: the program that serves the
  session looks for the server for two minutes, with the session's own key. Picture, sound, input and files stop when
  the server's word runs out (3 seconds) and start again only after a fresh one. Its next run cannot take a session over
  (`sameRunOnly`): an app that started again ends it at once, and a program that hung up without a word is waited for
  15 seconds only. Stop pressed without a line works at once and is told to the server as soon as there is one. The
  one connection to the sign-in screen (0068) does not return this way.
- The phone closes the picture when it loses the server, and the page took that for the end of the session. It now
  resumes. A channel that keeps closing, or carries broken messages, still ends it.
- One screenshot Android is slow to deliver is asked for again; only 15 seconds of silence end the session.
- While a device is away the page says "Waiting for" and its name.

## Consequences

- No new access: the hand-over needs the device's key, the same policy version, and an unexpired, unrevoked session.
- No database change.
- If the app does not start again (force stopped, phone off), the session still waits up to two minutes, as for a lost
  network, and the page says what it waits for.
