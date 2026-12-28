# 0089: An event log

Status: accepted December 28, 2026. The owner asked to "set up a logging system and record each and every event that
happens so that we can test everything". The error log (0085) says what failed; this says what led up to it.

## Decision

- **The website writes down, in order,** every button pressed, every request that changes something or is refused, every
  page, and, for a connection, its states and every message on every channel in both directions. One place wraps the
  sockets and the channels, so a new feature is in the log without doing anything.
- **Names, never content.** A message leaves its type and a short list of plain values (such as `monitor`, `status`,
  `reason`), and text only when it is one word of the protocol. Keys, pointer moves and data are only counted. A button
  leaves its label, except inside `data-private` (files, the list of windows), where only the place is kept. The server
  takes out email addresses, ids and long values once more.
- **Repeats within two seconds are one row with a count,** and pointer moves and pictures one row each time it is sent.
- **Only signed-in browsers can write,** at most 20,000 rows a day per account. Steps from before signing in are sent
  after it.
- **Kept 14 days,** deleted with the account, described in the privacy notice. Only the operator reads it, with
  `infrastructure/oracle/beacon-remote-events.sh`. No outside service receives anything.

## Not covered

What only the computer sees. Its answers to the viewer are in the log because they are messages; the sign-in service's own
log and `errors.log` hold the rest. The Android app's own screens, and guests who are not signed in.

When the testing it was made for is over, shorten what is kept or take it out.
