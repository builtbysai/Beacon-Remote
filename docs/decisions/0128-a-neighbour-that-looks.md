# 0128: A neighbour that looks

Status: accepted January 1, 2027. Second step of U1 in the [roadmap](../roadmap.md). Amends 0117 and builds on 0042.

## Context

When the home PC is gone, the page can say when it was last heard and whether the other computers of its network went with it
([0117](0117-why-a-computer-is-gone.md)). It cannot say whether the PC is still there at home with power, which decides between
"press a key or wake it" and "somebody has to go and look".

## Decision

- **The owner asks, from the gone computer's page.** "Ask a computer there to look" is offered only for a computer of the owner's that is
  not online, is not a phone, and has told its hardware addresses (which the server already keeps for waking it, 0042), and only while
  another of the owner's computers on the same network is online and its own user allows looking.
- **Allowed at that computer, off by default.** The Windows app's tray has "Look for my other computers here when asked". It is kept
  on that computer only, and checked again before each question is taken. The server offers the computer only while it says so.
- **One question, one word.** The server hands that computer the gone one's hardware addresses, once, for two minutes. It looks only at
  the addresses it already knows for those cards on its own networks (at most eight), asks each of them once on the wire, and answers
  "answers", "silent" or "unknown". It searches nothing, sends no request to any address it did not already know, and sends no address,
  name or other device of that network to the server.
- **Said as it was seen.** "Answers" means the computer's network card answered: it has power and is connected, and it may still be
  asleep (many cards answer while asleep) or its app may have stopped. "Silent" means it was known there and did not answer. "Unknown"
  means that computer had not seen it lately. Nobody is told "recovered" from this.
- **Kept a day,** signed by the computer that answered, only for the owner, and deleted with either computer.

## Not done

- Linux and Android do not look: Linux has no tray switch for it yet, and a phone leaves networks all day.
- Which of two computers answers when several may look: the one heard from last.
