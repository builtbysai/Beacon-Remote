# 0111: No game controllers for now

Status: accepted December 29, 2026.

## Problem

A controller plugged into the viewer's device should work in a game on the computer.

## What was tried

Windows can create a controller itself, without a driver (`InputInjector.InjectGamepadInput`). On the virtual PC with Windows 11 it accepted the input and an
"Xbox Virtual Game Controller" appeared among the devices. A program in front that
asked for controllers the way most games do (XInput) saw none while the input was sent, and `Windows.Gaming.Input` listed none.

## Decision

- Not built. A controller that games see needs a driver of its own. Signing one costs money, and installing somebody else's gives a
  third party a place in every computer's kernel.
- A mouse held in the picture and the keyboard work in games already. In full screen, browsers that
  allow it also pass on Alt+Tab, the Windows key and Escape.

## When to look again

When a virtual display is decided, which needs a signed driver too, or when Windows shows its own controller to games.
