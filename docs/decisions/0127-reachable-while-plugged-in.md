# 0127: Reachable while plugged in, with the screen off

Status: accepted January 1, 2027 (owner's go-ahead December 30, 2026). Off by default.

## Problem

A laptop in modern standby stops Beacon's app within seconds of its screen going off ([0124](0124-awake-while-used-and-asleep-is-said.md)).
It then cannot be reached until somebody touches it. Changing Windows' own power plan works, but it keeps the screen on too.

## Decision

- **A switch on the computer's page: "Stay reachable while plugged in".** Off by default. Only the owner sets it.
- **Only on mains power.** While the computer runs on its battery the switch does nothing, and it takes effect again
  within half a minute of being plugged back in.
- **The screen may go off; the computer stays awake.** Beacon holds the same request it holds while files or a terminal run
  (system and execution required), not the screen. Connecting switches the screen on as before.
- **The switch says what it costs:** the computer does not sleep by itself while plugged in, so it uses more power and may
  stay warm. A person's own Sleep, a closed lid and Windows' own critical battery still win.
- **It ends with the app.** Windows takes the request back by itself when the app ends. `powercfg /requests` names Beacon.

## Limits

- Windows only for now. The page offers the switch only to a computer whose app says it can do it.
- A computer that is shut down or hibernating stays unreachable.
