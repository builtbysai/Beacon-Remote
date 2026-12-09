# Windows clipboard sharing

Formatted text (December 4, 2026, roadmap M2): the same lane carries an optional `html` field beside `text` in a
write, a read reply and an Automatic push; the computer reads and writes Windows' "HTML Format" (at most 24 KB, larger
formatting is left out and the text still goes). Modes, approval and limits are unchanged. Images (December 8): PNG up to 1.5 MB, announced then sent in base64 pieces on the same lane, only after the viewer's `hello` and the computer's `mode` both say `images`; one answer per image (pieces after a refusal are ignored). Files follow.

Status: accepted and implemented, 26 November 2026 (the owner approved clipboard writing in both directions on
19 November 2026, each direction gated by a local approval on the device, and approved the proposals on
26 November). Source and unit tests exist; no device run is recorded yet. It supersedes the clipboard sentences of [ADR 0021](0021-access-policy-and-session-lifecycle.md) for
Windows ("the viewer's clipboard reaches the computer only as typed input") and gives Windows the same three modes
Android already has in [ADR 0053](0053-device-clipboard-sharing.md).

## Today

- Windows never writes its clipboard for a viewer. Ctrl+V in the viewer types the text as keystrokes (at most 256
  UTF-16 units per message).
- Windows reads its clipboard whenever the controller presses "Copy from computer", with no local setting, at most once
  a second, up to 16,384 UTF-16 units.

## Decision

1. **Three modes, chosen on the computer.** The person at the Windows computer picks **Off**, **Button only** or
   **Automatic** in the host window (Access tab). The default is **Button only**. The server and the viewer cannot
   change it, and a change takes effect for the session in progress.
2. **Off** reads and writes nothing, and says so to the viewer. This is a change for reading: today a controller can
   read without a local setting.
3. **Button only** moves text only on a press: "Copy from computer" reads, "Send clipboard to computer" writes.
4. **Automatic** moves copied text both ways without a press while a viewer is connected, and stops when the session
   ends. It is never the default and is never switched on remotely.
5. **Writing needs a local approval.** The first write in a session is a session permission request, `clipboard`,
   decided on the computer through the sharing card like files, drive and print ([P0-4](../rdp-vnc-parity-roadmap.md)).
   Approval lasts for that connection only. Choosing Automatic in the host window counts as that approval for the
   connection. Revoke, Stop, Pause and the end of the session clear it.
6. **Reading** follows the mode and needs control, as today. It does not need a separate approval.
7. **Control is required** for either direction, as for the keyboard; a view-only session has no clipboard. The
   clipboard has its own data channel, `beacon-clipboard-v1`, because the input channel carries messages of at most
   2,048 bytes and a write can be 8,000 characters. The approval is only asked while control is in use.
8. **Text only**, plus the bounded HTML beside it that Android uses. At most 8,000 characters to the computer and
   16,384 UTF-16 units from it. Images and files stay out of scope ([ADR 0056](0056-image-clipboard-proposal.md)).
9. **Protected content stays put.** Automatic skips a clip whose source marks it as excluded from history or monitoring
   (the `ExcludeClipboardContentFromMonitorProcessing` and `CanIncludeInClipboardHistory` formats that password
   managers set). A button press still works, because a person chose it.
10. **Never on the sign-in screen.** The sign-in worker keeps clipboard disabled
    ([signin-authority.md](../signin-authority.md)); typing there is keystrokes only.

## Limits and handling

- A write is a single call to set the clipboard text, then the viewer is told it was written. Writes are limited to one
  per second and 30 per minute; more ends the clipboard channel, not the session.
- Contents are never logged, never stored on the server and never put in a file. Logs may say that a write or read
  happened, its size, and its outcome.
- A write replaces what is on the clipboard. The host window says "The viewer set your clipboard" with the time of the
  last write, so a person who did not expect it can see it happened.
- The announced mode goes only to a viewer that says hello first, so older viewers keep working.

## What to build, in order

1. Protocol: a `clipboard` session permission scope (TypeScript and Rust), a `clipboard_write` input, and the mode
   announcement. Unit tests for the permission gate and the limits.
2. Windows helper: write support beside `read_text`, with the mode enforced on both read and write.
3. Host window: the mode control and the "last write" line; the approval line in the sharing card.
4. Viewer: "Send clipboard to computer", the Automatic behaviour, and a clear unavailable state when the mode is Off.
5. Device checks on Surfiena: each mode, approval and denial, revoke, expiry, protected content, and the sign-in screen.

## Not decided here

Images, files and rich formats beyond bounded HTML; clipboard history; clipboard sync across more than one viewer
(there is one controller at a time).

## As built

- Windows session helper: `clipboard.rs` (mode, read, write, protected-source check), `clipboard_transport.rs` (the
  channel: `hello`, `read`, `write`; replies `mode`, `clipboard`, `written`, `refused` with a reason), the `clipboard`
  live permission and its own flag bit beside files, drive and print. The old input-channel clipboard read honours Off.
- Setting: `%LOCALAPPDATA%\BeaconRemote\clipboard-mode.txt` (`off`, `button`, `auto`; anything else is Button only),
  written by the host window (Access tab, Clipboard) and read afresh by the helper. `clipboard-last-write.txt` holds the
  time of the last viewer write, for the host window; never the text.
- Viewer: `clipboard-client.ts`, a "Send clipboard to computer" button, the plain-words refusals, and in Automatic the
  browser's clipboard is sent when the page regains focus and text copied on the computer is written to the browser.
- Refusal reasons: `off`, `paused`, `needs-control`, `needs-approval`, `too-long`, `too-fast`, `unavailable`, `invalid`.

Still to do: the device checks listed above on Surfiena.
