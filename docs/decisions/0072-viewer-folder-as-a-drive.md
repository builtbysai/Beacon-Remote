# 0072: A folder on the viewer's device as a drive on the computer (roadmap M4)

Status: accepted and built read-only December 8, 2026 (`cloud_folder.rs`, `folder_transport.rs`, `folder_wire.rs`,
`folder-share.ts`; unit-tested, the lab run is in the roadmap's testing queue). The sharing window line and the
four-request limit followed the same day, and deletes and renames are refused through Cloud Files callbacks.
A new file saved into the drive cannot be refused that way; until read-write sends it to the viewer it stays on
the computer only until sharing ends (the lab run checks this). Read-write is built on `feat/folder-write` (December 22, not merged): the viewer's first message says whether changes are allowed, and files saved on the drive go to the viewer through the browser's own write-then-swap. Callbacks need `CF_CONNECT_FLAG_REQUIRE_FULL_FILE_PATH` (#271); without it no file on the drive opened. The owner approved drive redirection in the parity
plan; this record says how, so the build can start from an agreed design.

## What it is

RDP's drive redirection, the Beacon way: the person at the viewer picks a folder on their own device, and while the
connection lasts it appears on the computer as a drive letter (for example `B:`) in Explorer and in every program's
Open and Save dialogs. Opening a file there fetches it from the viewer; saving writes back. This is the opposite
direction of today's shared folder (ADR 0031 family, `drive_map.rs`), where the viewer browses a folder on the
computer; that stays as it is.

## Decision

1. **Computer side: Windows Cloud Files.** The owner's session program registers a Cloud Files sync root
   (`CfRegisterSyncRoot` and `CfConnectSyncRoot`, the mechanism OneDrive uses) under the owner's profile, named for the
   connection, and maps a drive letter to it with `DefineDosDevice` for the owner's logon session only. Entries are
   placeholders that Windows hydrates on demand through the fetch-data callback; no kernel driver is installed, and
   nothing runs as SYSTEM.
2. **Viewer side: the File System Access API.** The person picks the folder with `showDirectoryPicker()` (Chrome and
   Edge; other browsers do not offer the feature). Read-only by default; read and write only when the person ticks
   "Let the computer change files here", which the browser then confirms with its own permission prompt.
3. **On the wire: a new lane, `beacon-folder-v1`,** opened by the worker only after the viewer asks (`share_folder` attention input, advertised as `shareFolder` in the display message), relayed to the owner's session program like the other lanes. Requests go from the computer to the viewer (list a folder, read a byte range, write a byte range, create, rename, delete); the viewer answers. Reads are ranged (at most 1 MiB per request), so opening a large file streams it.
4. **Bounds on both sides.** The viewer only ever touches the folder the person picked (the API cannot reach outside
   it) and refuses paths with traversal or reserved names, as `drive_map.rs` does on the computer. The computer
   accepts only names Windows allows, at most 32 levels deep and 64k entries per folder, and treats every answer as
   untrusted data.
5. **Lifecycle.** The drive exists only while the lane is open. When the connection ends, is paused or the person
   stops sharing, the drive letter is removed and the sync root disconnected and unregistered, and its placeholders
   are deleted (`CfUnregisterSyncRoot`), so nothing of the viewer's files stays on the computer beyond what a program
   itself saved elsewhere. A file being written when the lane closes fails its write, like an unplugged drive.
   While the owner's desktop is locked the drive is removed the same way, and the viewer says so; it comes back by
   itself at the unlock (December 24).
6. **Visible.** The sharing banner on the computer says "Your viewer's folder is connected as B:" for as long as it is,
   and the viewer shows which folder it shares, with Stop sharing.

## Why this way

- Cloud Files is the only built-in way to show files that are not on the disk yet without a kernel driver; a WebDAV
  mapping depends on the WebClient service, which Microsoft deprecated in 2023 and which is off by default on new
  Windows installs.
- Placeholders keep opening a 2 GB folder instant: only what a program opens moves. RDP's own drive redirection copies
  eagerly and is slow over the internet; this is the "better than" point in the parity plan.
- The browser's own folder permission is a second consent the computer cannot get around.

## Costs and limits

- Chrome and Edge only (the File System Access API). Other browsers keep the files list.
- Programs that scan whole drives (indexers, antivirus) can trigger many fetches; the sync root is marked as not
  indexed, and the fetch callback is rate-limited (at most 4 in flight, the rest wait).
- Writes are written through to the viewer as they happen; a write the viewer refuses (read-only) fails in the
  program on the computer with "access denied".

## Not decided

- Whether several folders may be shared at once (start with one).
- The native viewer will use the same lane with its own file access, outside the browser's limits.

## Tests needed before it counts

Unit: the request and answer formats, path bounds both sides, the fetch rate limit, unregister on every end path.
Lab: share a folder from the viewer, open a 100 MB video and a small document on the computer, save a change back
(read-write), get "access denied" read-only, end the connection and see the drive and its placeholders gone.
