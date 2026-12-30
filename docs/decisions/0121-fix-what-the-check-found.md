# 0121: Fix what the check found

Status: built December 29, 2026, under the owner's go-ahead for the five opportunities (roadmap U6). Second step after [0118](0118-check-for-what-is-wrong.md).

## Decision

- **A finding may have a button.** Three so far, each what the person could do there by hand:

| Finding                      | Button                 | What it does                                                                                          |
| ---------------------------- | ---------------------- | ----------------------------------------------------------------------------------------------------- |
| A drive is almost full       | Empty the recycle bin  | Empties that drive's bin                                                                              |
| A drive is almost full       | Delete temporary files | In the person's own Windows folder for them: files neither made nor changed for a day, and not in use |
| Processor or memory is taken | Close the program      | Asks its windows to close, as their own button does. It may ask to save, or stay. Nothing is forced   |

- **Asked for on the spot.** Each button asks once and says what is lost. Nothing runs by itself, on a timetable or for several computers.
- **The computer decides what can be asked.** It accepts only a fix it offered in its last answer on this connection, once, by its name. No command, path or program
  comes from the page. While it is locked or paused it does nothing.
- **As the signed-in person,** on the owner's own unattended connection only, as the check itself. No administrator.
- **Afterwards it looks again,** so the result is what the computer says then. Its own log notes the kind of fix and the time, without names; Beacon's server hears nothing.
- **Never offered:** Windows' own desktop, which would offer to shut down; Beacon Remote; a folder for temporary files that somebody moved elsewhere, which may
  hold anything.

## Tested

Virtual PC, December 29, from the website in a real browser: a drive at 7 of 80 GB free was off the list after its bin was emptied; nine-day-old temporary files went and those of today stayed; a
program that took the whole processor at the lowest rank closed and the processor was off the list. **Not proven:** the same program at ordinary rank. There the virtual PC can hardly be reached,
SSH included, until it ends. The Windows app and its services now run ahead of ordinary programs, as the sign-in worker did already; it did not change that on the
virtual PC. On a real computer with every core busy the check itself took 4.3 seconds. A real slow PC has to show it.

## Not done

- Starting a stopped service or setting a name server needs an administrator: that stays with Windows' own prompt on the computer.
- Ending a program by force, uninstalling, and cleaning Downloads: too easy to lose something.
