# 0117: Why a computer is gone

Status: accepted December 29, 2026. First step of U1 in the [roadmap](../roadmap.md). Amends 0101, which kept no history.

## Decision

- **The server writes down changes, not reports:** online, locked or signed out, app not connected, asleep, off, lost, each with its
  time. They come from the signed reports a computer sends anyway; it sends nothing new.
- **For seven days,** then only the latest one stays, which says since when the computer is as it is. Only its owner sees them. They go
  with the computer and the account, and are part of the account's export.
- **"Lost" counts from when it was last heard,** after two minutes of silence. A shorter gap is not a change.
- **The other computers of its network speak for the network.** If one of the owner's own in the same place is online, the network works and
  the fault is at the computer. If they fell silent within two minutes of it, it is the internet or the power there. One that was shut down or
  went at another time says nothing. No device is asked anything for this.
- **What is not known is said to be unknown.** A computer without the status service, such as one with Linux, never says goodbye, so its silence is not
  called a crash.
- Phones are left out: Android stops them all day, and that means nothing.

## Tested

Virtual PC, December 29: network lost without a word, app closed for five minutes, restart to the sign-in screen. Each was named rightly, with its time.
Sleep, a pulled plug and two computers in one network need real devices.

## Not done

- Windows does not say whether a shutdown is a restart, so the first three minutes mention both.

- **Asking a neighbour to look.** An own computer in the same network could say whether that one device answers there. It needs a new permission at the
  computer and comes as the second step.
- An app that ended is told from Windows still running, but not whether it crashed or was closed.
