# 0106: A note to the person after support

Status: accepted December 29, 2026.

## Problem

After temporary support ([0038](0038-temporary-support.md)) everything is removed, and the person has nothing that says
what happened on their computer. Only the helper has a history ([0093](0093-history-that-stays.md)).

## Decision

- When support ends and somebody was connected, the support window says so before it goes: who, for how long, whether they
  could control the computer, how many files came and went, whether they recorded, and what else was allowed.
- It is made on the person's computer from what its own sharing window shows. Nothing about it is sent or kept on the server,
  and the helper gets no copy.
- It has no file names, screen contents, typed text or chat.
- "Could control it" and "allowed" are the words, not "did": the program knows what was permitted, not what a click changed.
- Until it is shown it lies in the private support folder, so it survives a crash of the window. The key and that folder
  are deleted before the note appears. Closing the note removes the programs; after ten minutes that happens by itself.
- Nobody connected: no note.

## In the same change

The person reads their helper a code of eight letters and digits, made from the key their computer made for this link. The helper
sees the same code and can connect only after saying it is the same; "Different" ends support. This finds somebody else who
opened the link first. It protects the helper from the wrong person, and every connection is still allowed at the computer.

Windows asked the person about its firewall in the middle of their first session, over everything else, because the WebRTC stack
opened a listening port to look up local names. Windows now does that lookup itself, as in the sign-in worker.

## Not done

An email or a saved copy of the note, and a list of what was changed in Windows: Beacon does not watch that.
