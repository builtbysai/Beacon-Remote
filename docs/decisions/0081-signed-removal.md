# 0081: Removal only by a signed order, from a protected place, that can be interrupted

Status: accepted, 2026-12-26. Changes how removal in [ADR 0039](0039-device-removal.md) is carried out, not what it does.

## Context

An owner can remove an offline computer from the website: access ends at once, and the computer uninstalls Beacon Remote
when it is next online, with nobody there. Reading the code for the security review showed that this rested on weak ground:

- The boot service deleted itself on any answer with status 410, the sign-in service on an unsigned body with it, and
  the host on an unsigned `uninstall: true`. Any proxy, captive page or wrong server in between could remove Beacon.
- The server answered 410 for a computer whose access was only revoked, so Revoke deleted the services.
- A computer that had seen its revocation stopped asking and could miss a removal requested later. The request also
  expired after 30 days.
- The one elevated cleanup started the uninstaller from the user's own folder, checked by its name only.
- A cleanup interrupted halfway could leave the service's key behind with nothing that would find it again. The server had
  already recorded the computer as uninstalled.

## Decision

**The order.** Only the server's signature removes anything. It covers a fixed label, the server's origin, the component
(`host`, `signin` or `boot`), the computer's id, that component's own public key, the nonce of the very request being
answered, and when the owner asked. So it cannot be used for another computer, another component, a later pairing, or a
second time. The HTTP status means nothing. The key (`REMOVAL_SIGNING_KEY`) is separate from every other secret, and a
production server does not start without it.

- The programs carry the public key of `remote.builtbysai.com`, and a published development key valid only for loopback
  servers.
- A self-hosted server's key is asked for once (`GET /api/removal-key`), after that server accepted the component, then
  kept and never replaced. This trusts the first answer, over the same connection that pairing trusted.
- Programs from before this decision still get the answers they act on, so existing installations stay removable. Until
  they are updated they keep the old weakness.
- Revoked and removed are different again: a revoked computer keeps its programs, keeps asking now and then, and can be
  removed later. A removal no longer expires.

**The elevated program.** What asks for administrator approval opens the agent first in a way that lets nobody write,
move or replace it, resolves where it really is, and checks that it is signed with Beacon Remote's own certificate, by
comparing the certificate itself. Cleanup prefers the copy under Program Files when it is the same version. Installing
the services copies the bytes of a program held and checked the same way. Libraries load only from Windows' own folder.
Trusting the certificate and withdrawing that trust now happen inside the agent, so no second program is started as
administrator. It is still one approval.

**The cleanup.** Local and ordered removal use the same code. It deletes files by name, never recursively, and leaves a
folder that holds anything else. The private key goes first and the public binding last, so an interrupted cleanup is
found and finished. A service that got its order writes a marker before it deletes anything; until it is done it carries
on at every start, without the network. The uninstaller does the same at the next sign-in, and the server is told that the
computer is uninstalled only after its services are gone. What installations share (the certificate, the camera, the
Ctrl+Alt+Del policy) goes with the last one, whichever Windows user it belongs to.

Uninstall also deletes the started part of a file whose sending was cut off; whole received files stay. The uninstaller
moves itself out of the program folder before its last message, so nothing waits there for someone to close it.

## Limits

- Whoever controls the server or its key can remove computers. That gives no access to them (ADR 0061, 0078).
- The first setup has to start from the user's own folder; it is locked and checked, but an older genuine version is
  accepted like the current one.
- Between deleting the service and its last files there is a moment in which a power cut leaves files without a service.
  The key is gone by then, and the next local uninstall by that Windows user finds the rest.
- Losing the signing key means computers must be uninstalled at the computer. It belongs in the encrypted backup.
- Windows' own firewall adds block rules for the session program when it first listens. They are Windows' records, do
  nothing without the program, and stay.
- If a computer is set up again while an earlier removal was unfinished, the old entry stays "Removal requested".

Related permission checks fixed in the same review: a pasted image is stopped when the permission is withdrawn while it
arrives (it was checked only at its first piece), a file that completes while sharing is paused is dropped, and a received
file never replaces one that took its name meanwhile.
