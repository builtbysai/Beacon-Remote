# 0102: Lock, sleep and sign out from the page

Status: accepted. The owner asked on December 28, 2026 for quick actions without a connection. Restarting is
[0043](0043-remote-restart.md) and has moved beside them.

## Decision

- **Same rule as a restart.** Only the owner, only for a computer that trusts them with control, and the computer checks
  its own setting again. People it is shared with do not get these.
- **Same way there.** One request at a time, valid two minutes, delivered once with the computer's signed presence, and
  recorded in the activity. It has a field of its own, so an app that does not know it does nothing.
- **Lock** happens at the first press: it loses nothing. Sleep, sign out and restart ask first.
- **Signing out is not forced.** A program with unsaved work can hold it up, as it can for a person there. Windows refuses
  it while the computer is locked, so then only sleep and restart are offered.
- **Sleep says whether waking will work:** only with another device of the owner's on, in the same network
  ([0042](0042-wake-on-lan.md)). It is offered only where Windows can sleep.
- **Computers with Modern Standby** sleep when their screen goes off, so that is what the app asks for there; the direct
  call is reported to fail or hibernate on them. Others are put to sleep directly.
- **After signing out** the computer is reachable only with unattended access, at its sign-in screen.
