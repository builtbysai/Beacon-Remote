# 0096: A Windows prompt pauses a session

Accepted, December 28, 2026. Changes [ADR 0012](0012-attended-desktop-availability.md) for administrator prompts only.

## Why

An attended session ended as soon as Windows asked for an administrator, with nothing but "Session ended." on the
other side. Someone who is being helped installs programs and changes settings, so this happened in the middle of
ordinary help, and coming back needed a new request and a new approval.

## Decision

- While Windows shows its own prompt on a computer that is in use and not locked, an attended session is **paused**, by
  the same pause the person has as a button ([ADR 0029](0029-native-windows-ui.md)): no picture is taken, the kept one is
  dropped, nothing is pressed, and no tool moves anything. The viewer reads "Windows is asking them for permission."
- Once the prompt is answered or canceled, the picture and control go on. What was held down is let go first.
- A **locked** computer still ends the session, as before, and so does anything Windows does not answer clearly. Coming
  back then needs a new request.
- The prompt itself is never shown or pressed from afar in an attended session. The owner's one console connection does
  show it and is unchanged ([ADR 0068](0068-one-continuous-console-connection.md)).
- A session may also start, and a question to the person stay open, while a prompt is up. It can still only be answered
  on the person's own desktop.
- The time limit, the renewal every second and the local Stop go on during the pause.

## Not changed

No elevation, no desktop switch and no wider rights: the helper asks whether its own desktop receives input
(`UOI_IO`) and whether the session is locked, both of which it asked before.
