# 0041: Switching displays and the remote cursor

Status: accepted, 2026-10-14

## Context

A computer can have several displays. A session is approved for one display (ADR 0013, the consent window names it), and
the viewer may only choose a display the computer itself reported (migration 006). Switching to another display must not
widen what the person agreed to.

## Decision

- **Switching is a new, separately approved session.** The viewer's Display menu (shown when the computer reported more than
  one display) ends the current session and requests a new one on the chosen display. Under attended access the person at the
  computer is asked again, and the prompt names the new display. Under the owner's own trusted-access policy the new session
  follows that policy. Nothing carries an approval from one display to another, and a display that was never approved is
  never reachable by a helper who only asked for another.
- The list of displays comes from the computer's heartbeat, so a display that is plugged in, removed or changes resolution
  shows up in the menu within a heartbeat, and a request for one that has disappeared is refused by the server (unknown
  display) or by the computer (display unavailable).
- **The remote cursor is part of the picture.** The capture draws the system pointer into the frame, so its real shape, hiding
  and movement are exactly the computer's, with no separate overlay to fall out of step. The viewer's own pointer over the
  video is a small dot instead of an arrow, so there is never a second arrow on top.
- Coordinates stay in the display's physical pixels with its origin, as before, which covers scaling and displays left of or
  above the main one.

## All displays at once (December 27, 2026)

The owner asked to see several displays together, each where it stands on the desk. **All displays** is one more entry in
the Display menu, for a computer that reports where each display is placed (`x` and `y`; older versions do not).

- It is a session of its own, like any other choice: the consent window says "All displays", and an approval for one
  display never becomes one for all.
- The computer captures each display and draws them into one picture, placed as Windows places them. Space that no
  display covers is black. The picture has the shape of the whole desktop and twice the pixels of the quality step in
  use (at most 3840x2160 and never more than the displays have), with one and a half times its data; the same controller
  lowers it when the network or the processor cannot keep up.
- The pointer uses the whole desktop as its area, so it crosses from one display to the next.
- The viewer remembers all or one for each computer. Before any choice, a trusted computer opens with all displays on a
  screen at least 900 pixels wide, and with its main display on a smaller one; a computer that asks each time opens with
  its main display. The one-connection viewer ([0068](0068-one-continuous-console-connection.md)) follows the same rule.
- Adding, removing or moving a display ends the connection, as before; the viewer connects again with the new layout.

Checked on the test VM with the signed build `91c942ec`: "all" with its one real display (a second one was only
pretended to the website), the pointer landing where it was tapped, main and back to all in about a second, and all again
after a page reload. Two real displays in one picture are covered by unit tests only so far.

The server must know this before a computer reports positions: an older server refuses the whole heartbeat. Going back to
an older server therefore needs the older Windows version too.

## Not done

A live preview of each display in the menu, and
switching without the brief gap while the new session is set up. Rotation and hot-plug behaviour need a computer with
a second monitor to verify.
