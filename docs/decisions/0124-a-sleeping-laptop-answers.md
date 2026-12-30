# 0124: A sleeping laptop answers, and stays awake while used

Status: built December 30, 2026.

## Problem

Many laptops sleep in modern standby: the screen is off and the network goes on. The site then says "Online", which is true, but Connect failed on the lab laptop with
"Could not reach the computer. A firewall or VPN may be in the way." Windows gives nobody a picture of a screen that is off, and Beacon gave up at once. Asking
Windows for the display, as Beacon did at the password prompt, does not wake such a laptop. One step of the pointer does.

Nothing told Windows either that the computer was in use from elsewhere. A long copy, or somebody who only watched, could end in sleep.

## Decision

- **Connect wakes the screen.** If the picture cannot be opened, Beacon moves the pointer one step and back, and tries for up to six seconds. Only at the start of a connection
  the person was let into; a screen that goes off later is not switched on again by force.
- **While somebody looks, the screen stays on.** While only files, a terminal or a copy between two computers run, the computer stays awake and its screen may go off.
- **It ends with the connection.** Windows takes the request back by itself if the program ends. `powercfg /requests` names Beacon and "Beacon Remote is in use".
- **The person at the computer still decides:** Sleep, a closed lid and an empty battery win.

## Limits

- A laptop that has switched its network off in standby does not answer; the site then says so ([0105](0105-asleep-off-or-lost.md)).
- Linux does not ask to stay awake yet.
