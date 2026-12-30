# 0120: Go on where you were, on another device

Status: built December 29, 2026, under the owner's go-ahead for the five opportunities (roadmap U4). Works with [0068](0068-one-continuous-console-connection.md),
[0078](0078-approve-each-browser.md) and [0076](0076-several-people-on-one-computer.md).

## Decision

- **Connect on a second device asks once:** "Go on with this computer here?" It shows only when another browser of the same account has the connection.
- **One press moves it.** The connection there ends, then this browser opens its own, with its own approval and proof. Nothing of the first one is passed on.
  A browser the computer does not know gets the usual approval first; until then the first connection stays.
- **The first page does not fight for it.** It says "Open on another device now." and offers "Go on here". For a minute the server also refuses it a connection it
  asked for by itself.
- **What moves is two names:** the open tool (picture, files, terminal, check) and the display. They stay in the server's memory while the connection lasts, not in
  the database or the log. No file names, addresses, clipboard or typed text. The other device alone can ask for them, with the same account.

## Why the first one ends before the second one shows its picture

The roadmap wanted the opposite order. A computer serves one connection of its owner at a time, by its lock and sign-in screens' rules, and two would mean
two that could drive. The gap is a few seconds. If the second one fails, the first page is one press away.

## Limits

- A terminal starts again ([0080](0080-a-terminal-on-the-owners-connection.md)). What the first page was copying from or to its own device stops with it; copies between computers
  ([0119](0119-devices-that-reach-each-other.md)) go on.
- For computers without unattended access nothing changes: somebody there allows each connection.
