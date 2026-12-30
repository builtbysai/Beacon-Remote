# 0118: Check for what is wrong

Status: accepted December 29, 2026. First step of U6 in the [roadmap](../roadmap.md): it reads and changes nothing.

## Decision

- **"Check" beside Files and Terminal,** and under More while connected. The computer looks once, for about five seconds, and the page says what is
  wrong and what helps.
- **Only on the owner's own unattended connection** ([0068](0068-one-continuous-console-connection.md)), on a channel of its own, `beacon-check-v1`, opened when
  the page asks. No new right: the terminal there could find out the same. While the computer is locked or paused it waits.
- **As the signed-in person,** from what Windows tells every program: no administrator, no driver, no program started.
- **Findings, not logs.** The computer sends a code and what it needs: a program's name with how often it crashed, a service's, a printer's, a drive letter. No
  file names, no event texts. The words are on the page. Beacon's server sees none of it, and nothing is kept or logged.
- **A healthy computer gives an empty list.** Each rule leaves out what is normal, and what could not be read is named.

## What it looks at

| Area     | A finding when                                                                                                                                               |
| -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Drives   | Almost full, as in [0101](0101-how-a-computer-is-doing.md); with the size of the recycle bin, Downloads and temporary files                                  |
| Services | One that printing, sound, network, Wi-Fi or shared folders need is stopped, or any that starts with Windows ended with an error                              |
| Crashes  | A program stopped working three times in seven days; Windows went off without shutting down; a drive or file system reports errors                           |
| Load     | The processor over 85% for four seconds, memory over 90%; with the program that takes most of it, if one does                                                |
| Network  | The router loses 15% or takes 50 ms; a name server does not answer. It asks only the router and the name servers the computer uses already, and names nobody |
| Printer  | The default one is offline, paused, jammed, empty or reports an error                                                                                        |
| Restart  | Updates wait for one, or thirty days without one                                                                                                             |

## Tested

Virtual PC, December 29, with the website in a real browser: a drive filled to 5 GB, the print service stopped, a program that crashed three times and a
name server that does not exist were all found in 6 seconds, and the first, second and fourth were gone after the repair. Before that it named one thing, rightly: this
program's own eight crashes of that week, fixed the same day. Real drives, printers, Wi-Fi and a busy real computer are still to be seen.

## Not done

- **Fixing with a button.** The next step: a short fixed list, each asked for on the spot. What needs an administrator stays with Windows' own prompt.
- Heat of the processor and the health a drive reports about itself need a driver or an administrator.
- Linux computers and phones do not offer it.
