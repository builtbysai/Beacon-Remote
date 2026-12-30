# 0122: A window for each monitor

Status: built December 30, 2026 (roadmap G3, the part without a driver).

## Decision

- **One connection, one picture, one driver.** Display › "In its own window" opens a browser window for a display. It shows its part of the picture of all
  displays ([0068](0068-desktop-in-one-connection.md)) and hands its mouse, pen, wheel and keys to the viewer at the same place in that picture. The computer sees one
  viewer, as before: nothing new is asked of it, and no new permission exists.
- **The viewer keeps the displays without a window.** Closing a window brings its display back. After the last one, what was shown before comes back too.
- **Windows go with the session.** They close when it ends for good, when the page is left, when one display or one program is chosen, and when a display is gone. While
  the connection is being made again they are empty.
- **Stop and the bar** on the computer stay as they are.
- Not offered on a phone.

## Rejected

- **A connection for each display:** two pictures to encode, and two drivers where one is allowed.
- **Cutting on the computer:** a new message and a second encoder for the same pixels.

## Limits

- All displays together are at most 3840x2160. Two of 1920x1080 are sharp; larger ones are scaled down. One display shown alone is at its own size.
- The browser asks once to allow pop-up windows.
- A window the browser gives no focus (always on top of another) types nothing.
- Touch in such a window is the trackpad or tap chosen in the viewer.

## Tested

Virtual PC, December 30, in a real browser. It has one display, so the page was told that its left and right halves were two. Real mouse and keys in the second window: a
click opened a program, the menu came up at the pointer, typed text arrived, the window was made larger, and closing it brought the whole picture back. Tests cover three
displays of different sizes and places. **Not proven:** a computer with real monitors, also with different scales and one unplugged.
