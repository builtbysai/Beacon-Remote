# 0087: Input names the picture it was aimed at

Status: accepted, December 28, 2026. Changes parts of ADR 0068 (several monitors) and roadmap M7 (one window).

## Problems found

- Touch and pen landed on another display. Windows counts synthetic pointer positions from the top left corner of all
  displays together; Beacon counted from the main display. They agree only when no display is above or left of the main
  one. Measured on a computer with one display above and an upright one beside the main one: every touch was off by 1339
  pixels or was lost.
- Right after switching displays, a press aimed at the old picture acted on the new display.
- A finger or pen step lost while the picture changed size made the next one invalid, which ended the connection. So did a
  display being plugged in, removed or resized, and a pointer position just outside a window that had shrunk.
- A shown window that was moved to another display was cut out of the wrong display's picture. On an upright display it
  could not be shown at all.

## Decision

- What is shown has a number. The display message carries it in `id` (`signin-primary`, then `signin-primary-1` and so on).
  It changes with the display, with the window shown and with that window's size. Moves, touches and pen steps carry the id
  they were aimed at; one for an earlier picture is dropped. A mouse press counts only after a move on the picture shown now.
- The viewer holds pointer input back until the new picture is on its screen, then places the pointer on it.
- A touch or pen step that does not follow from the last lifts what is held and goes on. It never leaves anything pressed. A
  malformed message, a repeated finger or a position outside a whole display still ends input.
- On the owner's desktop a change of the displays releases what is held, finds the shown display again by its Windows name
  (else the main one) and goes on. On the sign-in screen it still ends the connection.
- While the viewer holds a button, finger or pen down, the cut-out of a shown window stays where it was, so dragging the
  window does not move the drag's own target. Afterwards the picture follows it, also to another display.
- The display message lists where each display stands (`screens`), and the viewer draws them to choose from.
- The bar on the owner's desktop takes the scale of the display it is on, can be dragged from anywhere on it to any display,
  remembers its place while the service runs and shrinks to its dot and Stop. It never disappears.
