# 0116: One picture for several viewers

Status: accepted and built December 29, 2026 (`share.rs`). Roadmap P0 7 and G2.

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
  It never holds the others back. A full line may hold it up for a quarter of a second; then it goes alone for ten. Any viewer shares only
  once its line has had room for three seconds, because joining costs it a whole picture.
- **What this computer can do is decided once for all**, by the process that encodes. When it steps down because of the load, or up because its
  line is good, it says so with its last picture; the others meet it there, upwards only if their own line is good too. Without this
  they parted at every change, each encoded again, and that load parted them further.
- The process that offers **stops offering when its own right to the picture ends**: a pause, a prompt, Stop, a lost lease, a lost viewer.
  The others notice the closed pipe and go on by themselves with a full picture. Nobody's picture depends on somebody else's session.
- A new or returning viewer needs a full picture first. It is asked for once for all, no more often than today.
- The way between them is a local pipe that only the same person's session can open, and each side checks that the other is this very
  program of the same installation. Encoded pictures only: no input, no files, no keys, nothing written to disk.
- With one viewer the pipe is there, but no picture goes into it.
- A process that takes pictures captures nothing itself. So before each one it asks what its own capture would have asked: is this still the
  person's own desktop, not a prompt or a lock screen.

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

Going back means encoding for each viewer again, which stays in the program for every
other case anyway.

## Tested

Virtual PC with a software encoder, December 29, a window of moving noise, the computer under other load:

| Three viewers    | Before               | After                   |
| ---------------- | -------------------- | ----------------------- |
| Picture          | 10 to 17 a second    | 26 to 29 a second       |
| Quality          | 360p to 720p, apart  | 720p or 1080p, together |
| Each further one | As much as the first | 4 to 6 % of a core      |
| All, against one | About 2.4            | About 1.1 to 1.25       |

At 540p and below encoding costs little, and what each process needs for itself weighs more: about 1.9 there.

- Pause and an administrator prompt: no picture for anybody; all three back within two seconds.
- One viewer's right withdrawn: that one ends, the others go on. The encoding process killed: the last viewer went on, 36 pictures in the two
  seconds after. Stop: nothing more for anybody.
- One of three on 1 Mbit/s with 5 % loss: it went alone after 0.3 s and had 9 to 10 pictures a second, the others 27 to 29. Such a line varies: in
  two other runs it had no picture for the half minute watched, before and after the change to join later; the live version had 2 to 10.
- First picture 0.8 to 0.9 s after the offer, as before. A flash on the screen reached the one that takes the picture and the one whose process
  encodes it at the same time: 0 and 0.7 ms apart at the median, 126 flashes.
- Linux desktop, three viewers, a small moving window: 32 % for the process that encodes, 2 to 3 % for each other; changes of quality together.

Not tested: pause, crash and weak line on Linux, a graphics-card encoder, all displays in one picture, real lines and a real PC.
