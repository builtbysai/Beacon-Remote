# 0116: One picture for several viewers

Status: proposed December 29, 2026. Not built. Roadmap P0 7 and G2.

## Problem

Each viewer has a process of its own on the shared computer, which captures and encodes the same screen again. That keeps every
permission, Stop and end apart, and it costs: with movement, three viewers take about 2.3 times the processor of one. The aim is
less than 1.3 times.

## What the cost consists of

Software encoder at 1280 × 720, from the program's own ten-second summaries: capture and conversion take 3 to 4 ms per picture,
encoding 9 to 12 ms.

| Shared            | Three viewers against one, by those numbers |
| ----------------- | ------------------------------------------- |
| Nothing           | 3.0                                         |
| Captured picture  | About 2.5                                   |
| Finished, encoded | About 1.0, plus sending                     |

Sharing the capture alone misses the aim. The encoded picture has to be shared.

## Decision

- **The processes stay apart**, one for each session. One process for all would put every viewer's permission, keys and end
  into the same memory.
- The first process that encodes a display **offers its encoded pictures** to the others on this computer. Another one that wants the
  same display at the same quality takes them; everything else about it stays as it is: its own connection and keys, its own
  lease, pause and Stop, checked for each picture just before sending, as today.
- **Each viewer keeps its own quality.** A viewer whose line needs less, or is behind, leaves the shared picture and encodes for itself.
  It never holds the others back. It may join again when its quality has been the same for some seconds.
- The process that offers **stops offering when its own right to the picture ends**: a pause, a prompt, Stop, a lost lease, a lost viewer.
  The others notice the closed pipe and go on by themselves with a full picture. Nobody's picture depends on somebody else's session.
- A new or returning viewer needs a full picture first. It is asked for once for all, no more often than today.
- The way between them is a local pipe that only the same person's session can open, and each side checks that the other is this very
  program of the same installation. Encoded pictures only: no input, no files, no keys, nothing written to disk.
- With one viewer nothing is offered, and nothing changes.

## Rejected

- **One process for all viewers.** Cheapest, but a fault or a mixed-up permission in it reaches everybody.
- **A server that hands one picture to all.** The picture would pass a server in readable form.
- **One quality for all.** The worst line would decide for everybody.

## Risks

- A program of the same person could ask for the picture. It can already capture that screen itself, so the check of the other side is a second
  line, not the only one. The lock screen and administrator prompts are never offered; that connection (0068) stays as it is.
- Two viewers at different qualities save nothing. The usual case, a helper and the owner on good lines, does.

## Built and accepted in this order

1. The offer and the taking in one process under test: same bytes, a slow taker leaves, an offer that ends is replaced.
2. The pipe and its checks, on Windows and Linux; a stranger is refused.
3. The virtual PC and Linux, moving window, three viewers: under 1.3 times one, and no worse first picture or key-to-screen time.
4. By hand for each of the three: pause, Stop, removal and a lost network of one, while the other two go on.

It starts after the current release is proven. Going back means encoding for each viewer again, which stays in the program for every
other case anyway.
