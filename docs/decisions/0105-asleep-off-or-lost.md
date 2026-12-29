# 0105: Asleep, off, or lost

Status: accepted December 28, 2026. The product brief asks that the website says apart a computer that sleeps, one whose app
is not connected and one that is off.

## Decision

- **The computer says it itself, as its last word.** The availability service (0023) already sends a signed report every 15
  seconds. Windows tells services before it sleeps and before it shuts down; the service then sends one more report,
  with the state `asleep` or `off`. Nothing new is reported otherwise, and nothing about why.
- **It counts until the computer is heard again,** days later too. The website stops showing the computer as online at
  once, not after 45 seconds, and offers to wake it at once.
- **Before the network goes.** The service asks for Windows' early notice of a shutdown. With the ordinary one, the
  network stops at the same moment.
- **Fast startup.** Windows often shuts down by signing everybody out and hibernating, which looks like sleep. Sleep with
  the owner signed out is therefore called off. A computer left asleep at the sign-in screen is called off too: that is
  wrong, but waking it is the same.
- **A computer that loses power or its network says nothing,** and stays "Offline".
- **Phones do not say it:** Android gives no such notice worth relying on.

## Measured

Virtual PC: the report left 14 ms after Windows announced the restart, and arrived at a recorder on the same computer. The
lab's own line to the server ends earlier than that, so the website's side is covered by tests only. The virtual PC cannot sleep:
that needs a real computer.
