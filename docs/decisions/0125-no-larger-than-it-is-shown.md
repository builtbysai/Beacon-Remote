# 0125: The picture is no larger than the viewer shows it

Status: built December 30, 2026; measured on the lab laptop the same day: a key and its picture in 60 ms instead of 113. NVIDIA and AMD cards are not proven.

## Problem

The owner's desktop is sent at its own resolution so that small text is sharp (ADR 0068). A laptop with 2736x1824 seen in a browser window that has room for 1170x780 sends
five times the pixels anybody sees. On the lab laptop converting and encoding took 27 ms of the 115 ms between a key and its picture, and the browser then shrinks the result.

## Decision

- **The page says how much room the picture has,** in screen pixels, once that has stayed the same for a moment. Zooming in counts, so a zoomed picture is sharp again.
- **The graphics card makes the picture that size** in the step that converts it anyway. Nothing smaller than 85 % of the screen is worth it, so nearly full size stays full size.
- **Only on the graphics card.** Without one the picture stays as it is: shrinking on the processor would drop whole lines of small text. So does the picture of every monitor
  at once, of one window, and with a pointer too large for the viewer to draw.
- **The sign-in screen keeps its one size.** One viewer, one picture: nobody else's gets smaller.

## Limits

- Changing the size starts a new encoder, with one large picture. Until it has arrived the page holds back the pointer, not the keys.
- Only for the owner's Windows computers. Linux and phones send what they sent before.
