# 0108: Pointing and drawing for support

Status: accepted December 29, 2026.

## Problem

Helping somebody often means "press this, up there". A helper who may only watch can say it but not show it, and one who may
control has to take the mouse away from the person they are teaching.

## Decision

- In the viewer, "Point" turns the pointer into a marker: moving shows a dot on the computer's own screen, pressing draws a line.
- The helper's short name stands beside the dot, so several helpers can be told apart.
- Marks fade by themselves: the dot after 2.5 seconds, a line after six. There is no clear button and nothing to clean up.
- The marks lie in a window that takes no press and never gets the focus. While pointing, no mouse or touch reaches the computer from the
  viewer, so pointing never clicks. The keyboard is unchanged.
- Marks never cover Beacon's own windows, so nobody can hide Stop or change what a question says by drawing on it.
- It comes with seeing the screen and is no permission of its own: it reads nothing and changes nothing. Pausing takes the marks
  off at once, and they end with the connection, a lost line or Stop.
- The marks are part of the shared picture, so every viewer sees them, and so does a recording.

## Limits

The channel `beacon-pointer-v1` takes two short messages: a point, and a point of a line, each as shares of the shared display. Anything
else ends the channel. More than 240 a second are dropped, and a drawing keeps its newest 3,000 points. Positions are not logged.

## Not done

The owner's own unattended connection has no Point: there is nobody at that computer to show something to. Phones as the shared device
have none either; that needs Android's permission to draw over other apps. Shapes, colours and text are left out.
