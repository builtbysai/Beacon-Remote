# 0085: An error log

Status: accepted. The owner asked for error and crash logging on December 27, 2026, after sound failed during a phone
test and nothing had written down why.

## What there was

The sign-in service's protected log, the feature relay's log, and the server's request log. The website reported nothing,
no Windows program wrote down a crash, and the server answered 500 without keeping the reason.

## Decision

- **One table, one row per kind of failure** (`error_reports`): which part, which build, what failed, where in the
  program, how often, first and last time. Kept 30 days after it last happened, at most 2000 kinds.
- **No account, computer or address in it.** A report names a place in our own code. Senders take out email addresses,
  the names in folder paths, whole drive and network-share paths in a message, and the secret part of page addresses; the server does it again, with ids, addresses and long
  values. The server's own failures leave out the message, which can quote what somebody typed.
- **Website:** errors nothing caught, and a failure while drawing the page, which now shows a page with Reload instead of
  nothing. At most five per page load. A lost network or a refusal the person was told about is not an error.
- **Windows programs:** crashes, including those in Windows' own libraries, failures worth knowing (sound capture, the
  sign-in worker), and why each connection ended, which is counted and is not an error. They are written to `errors.log`
  (`%LOCALAPPDATA%\Beacon Remote`, or the sign-in service's protected folder) and sent every five minutes.
- **Anybody can send a report,** because a page can fail before sign-in. So reports are limited per address, bounded in
  size and number, shown to nobody but the operator, and never trusted: they are text in a table.

The operator reads them with `infrastructure/oracle/beacon-remote-errors.sh`. No outside service receives anything.

## Not covered

The Android app. Page reports name the built file and position, not the source line.
