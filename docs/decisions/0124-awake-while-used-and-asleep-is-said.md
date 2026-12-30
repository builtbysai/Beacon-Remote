# 0124: A computer stays awake while used, and a laptop says when it sleeps

Status: built December 30, 2026.

## Problem

Many laptops sleep in modern standby: the screen is off and the network goes on. The site then says "Online", which is true, but Connect failed on the lab laptop with
"Could not reach the computer. A firewall or VPN may be in the way." Windows gives nobody a picture of a screen that is off, and Beacon gave up at once. Asking
Windows for the display, as Beacon did at the password prompt, does not switch such a screen on. One step of the pointer does, as long as programs still run.

Nothing told Windows either that the computer was in use from elsewhere. A long copy, or somebody who only watched, could end in sleep.

## Decision

- **Connect switches on a screen that is only off.** If the picture cannot be opened, Beacon moves the pointer one step and back, and tries for up to six seconds. Only at the start of a connection
  the person was let into; a screen that goes off later is not switched on again by force. This is for a computer that works on with its screen off.
  It does not reach a laptop in modern standby, below, and is not proven on a real computer yet.
- **While somebody looks, the screen stays on.** While only files, a terminal or a copy between two computers run, the computer stays awake and its screen may go off.
- **It ends with the connection.** Windows takes the request back by itself if the program ends. `powercfg /requests` names Beacon and "Beacon Remote is in use".
- **Asleep is said.** Within seconds of this sleep (22 s at most on the lab laptop) Windows stops the programs of the session, Beacon's app too; only services go on. No service may switch the
  screen on (Windows refuses it: error 50), so nobody can reach the desktop until somebody touches the computer. Windows does not announce this sleep to services as it does
  the older one. The availability service therefore looks itself: the screen is off, and the app used no processor time since the last report. It then reports `asleep`
  ([0105](0105-asleep-off-or-lost.md)), and goes back to the ordinary reports within a second of the screen going on. The site offers neither Connect nor Windows sign-in then.
  Windows lets the programs run for some seconds now and then while the computer sleeps on; up to half a minute of that does not count as awake.
- **The person at the computer still decides:** Sleep, a closed lid and an empty battery win.

## Limits

- A laptop asleep cannot be connected to until somebody presses a key. Who needs it from elsewhere sets Windows not to sleep while plugged in.
- When the app is not running, sleep cannot be told from an idle computer; the site then says "Locked" or "App not connected".
- A laptop that has switched its network off in standby does not answer; the site then says so ([0105](0105-asleep-off-or-lost.md)).
- Linux does not ask to stay awake yet.
