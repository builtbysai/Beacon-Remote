# 0101: How a computer is doing

Status: accepted. The owner asked on December 28, 2026 for a health panel, with an alert when a drive gets low.

## Decision

- **What a Windows computer says, with its presence:** how busy its processor is, memory in use, free and total space of
  its own drives by letter, the graphics card's temperature, and whether it can sleep. Numbers only: no names of drives,
  files, programs or shares. The server refuses a report with anything else in it.
- **Only the latest report is kept,** on the computer's row, and only its owner sees it. There is no history.
- **Almost full** is less than a tenth free and less than 20 GB, so a small drive counts early and a very large one does
  not count while hundreds of gigabytes are free. It ends a quarter above that, so it does not come and go. Partitions
  under 4 GB are ignored: they are recovery and firmware ones.
- **Told once per drive** until it has room again: in the bell, and on phones that chose device alerts
  ([0094](0094-alerts-on-a-phone.md)). No email. An unplugged drive is not one that has room again.
- **Looking never delays presence.** A drive that wakes up can take seconds to answer; that happens on a thread of its
  own, every ten seconds.

## Temperature

Windows gives programs no reliable temperature of the processor. Tools that show it load a driver into the core of
Windows, which is not worth the risk in a remote control app. The graphics card's comes from the same place as Task
Manager's; many built-in ones say nothing, and then nothing is shown.

## Not done

Phones do not report their health. There is no alert for heat, processor or memory, and the limit cannot be changed.
