# 0099: Saving to the person's own Google Drive

Status: accepted December 28, 2026; built. On since December 29, after a real save by the owner. The owner asked for an explicit
export of chosen files and cleaned reports, with the narrow permission only.

## Decision

- **"Save to Google Drive" next to every "Save":** files and folders chosen in the shared folder, a file the other side
  offers (up to 512 MB), a recording, and the connection's numbers under Connection. Nothing is copied by itself.
- **The bytes go from the browser straight to Google.** Our server never sees the file or its name.
- **One permission, `drive.file`:** the app reaches only what it made itself. It is asked for on its own the first time
  someone saves there, never with Google sign-in, and any Google account can be chosen.
- **The server keeps Google's lasting permission,** encrypted under its own key from `SESSION_SECRET`, and hands the
  person's own browser tokens for an hour. Only the browser that asked can finish connecting. Disconnect in Settings and
  deleting the account withdraw it at Google.
- **Files land in "Beacon Remote"** with their folders. Nothing there is replaced; a second copy stands beside the first.
- **Sent in pieces of 8 MB.** A lost piece goes on from where Google has it; a busy Google is tried again for about a
  minute; a full Drive says so. The last piece goes only when the whole file is there, so half a file never appears.
- **The connection report** holds what the panel shows: speeds, times, kind of route. No name, address or id.

## Cost

None: Google charges nothing for the Drive API within its limits, and the files count towards the person's own storage.

## Tested

Server: with a stand-in for Google (`drive.test.ts`). Browser: 20 MB in real Chrome under the live site's content rules
against a stand-in over HTTPS, with a connection cut in the middle; it arrived identical. The Files window: a folder with
subfolders from the test computer. **Not tested: Google itself.** That needs the steps below.

## Switching it on

In the Google Cloud project that has Beacon Remote's sign-in client:

1. Switch on the Google Drive API.
2. Add the permission `.../auth/drive.file` to the consent screen's data access.
3. Add `https://remote.builtbysai.com/api/drive/callback` to the sign-in client's redirect addresses.

Then set `GOOGLE_DRIVE_ENABLED=true` on the server. While the consent screen is in "Testing", Google ends the permission
after seven days and the person connects again.

## Going back

Remove `GOOGLE_DRIVE_ENABLED`: the buttons disappear. Files already in someone's Drive are theirs.
