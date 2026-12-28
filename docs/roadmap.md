# Beacon Remote roadmap

Updated December 28, 2026. This is the one current plan. The previous version, with the measurements and the story of each
milestone, is [in history](history/roadmap-2026-12-28-before-cleanup.md); do not copy a status from history without
checking it. Every feature compared with RustDesk is ticked off in [rustdesk-gap.md](rustdesk-gap.md).

Source, CI and virtual devices do not prove a real device, network or person: what still needs one is in the testing
queue below.

## Goal

After a one-time setup, the owner's computers and phones are reachable from anywhere with one click and one connection:
powered off, locked or signed out, through the Windows password, onto the desktop, with everything behaving as if local
and nothing to approve again. The bar for a keystroke to reach the picture is 25 ms.

## Where it stands

| Area                | State                                                                                                                                                                                                    |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Production          | What is live, and since when, is only in [deployment.md](deployment.md)                                                                                                                                  |
| Signing in          | Passkey, emailed link, password with a leak check, two-step codes. Google: the button is live, a real sign-in is still to be done                                                                        |
| Adding a device     | One address with a code, for Windows and Android ([0088](decisions/0088-one-address-for-a-new-device.md)); one installer question, one administrator prompt                                              |
| One connection      | Lock screen, password, desktop, administrator prompts and Switch user on one connection ([0068](decisions/0068-one-continuous-console-connection.md))                                                    |
| Attended sharing    | Asks at the computer or phone; a Windows prompt pauses it ([0096](decisions/0096-a-windows-prompt-pauses-a-session.md)); nobody allows their own request (0095)                                          |
| Several people      | One desktop, one driver at a time, permissions per person, hand over and take back (0076, 0077)                                                                                                          |
| Tools               | Files, clipboard with pictures and files, shared folder, printing, sound, camera, terminal, port tunnel, recording, privacy screen, restart, wake, lock, sleep, sign out (0102), chat, monitors, windows |
| Android host        | Video, touch, typing, files, unattended connect, wake-up by push (0091), copy text from a picture (0092)                                                                                                 |
| Alerts and activity | Website, email and phone alerts (0090, 0094), activity log and warnings, event log without contents (0089), health and nearly full drives (0101)                                                         |
| Response time       | 71 ms at the median on the test VM, about 38 ms of it the VM's own screen ([0071](decisions/0071-latency-budget-and-direct-video.md))                                                                    |

## Next, in order

1. **Saving to Google Drive:** built and off ([0099](decisions/0099-saving-to-google-drive.md)). Needs the owner's steps in
   the Google console, then a test with a real Drive.
2. **Encode once for several viewers**, if a real computer needs it. Three viewers took about 60% of the virtual machine's
   processor, which has no graphics card to encode with (December 25).
3. **Response time**, on a real computer with a graphics card: the picture staying on the card
   (`picture-on-card`), 120 Hz, H.265 and AV1.
4. **The sandboxed network process** ([0069](decisions/0069-signin-network-broker.md)): built, off, waits for a security
   review.

## Testing queue

Built and tested as far as a virtual machine or phone allows. How to run and record a result:
[testing-remaining.md](testing-remaining.md).

| What                       | Needs                        | Passes when                                                                                                              |
| -------------------------- | ---------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| Phone wake-up              | A real phone                 | Asleep for an hour, it answers Connect; also with the maker's battery saver on                                           |
| Copy text from a picture   | A real phone                 | Text from a screenshot is right and lands on the clipboard                                                               |
| Touch, pen, relative mouse | A phone, a stylus, a 3D game | Pinch and scroll as on Windows; pressure changes the line; the view turns without hitting an edge                        |
| Several monitors           | A real computer with two     | Each alone and all together, also with different scales                                                                  |
| Camera and sound           | A real camera, headphones    | The camera is offered in a video call; sound is in step with the picture                                                 |
| Cold boot and wake         | A real computer              | Off, then Wake and connect reaches the desktop                                                                           |
| Picture stays on the card  | A graphics card              | The log says "picture stays on it", right through a lock, an administrator prompt and a monitor switch, and it is faster |
| A lossy network            | A mobile connection          | The picture recovers at once; the relay takes over when no direct path exists                                            |
| Emails                     | Gmail, Outlook, a phone      | Readable in dark mode and with pictures off                                                                              |
| Google sign-in             | The owner                    | One full sign-in                                                                                                         |

## Later

Each needs its own decision record first.

1. A publicly trusted signing certificate, updates with rollback, an independent security review.
2. A native viewer for Windows and macOS.
3. macOS and Linux computers ([0066](decisions/0066-hosting-beyond-windows-and-android.md)), an iPhone viewer, a one-step
   own server.
4. Teams with access requests and audit export ([0065](decisions/0065-organization-roles-policy-and-audit.md)).
5. Scoped, revocable access for an AI agent ([0064](decisions/0064-semantic-ui-targets-for-agents.md)).

## Needs the owner

- Administrator prompts for a person you allow: designed in
  [0097](decisions/0097-administrator-prompts-for-a-person-you-allow.md), not built. It would give that person everything
  the owner can do on that computer.
- Crashlytics, Performance Monitoring and export to Google Drive: each waits for a yes.
- A relay near both ends (Cloudflare or own servers): a cost.
- Driver signing, for the viewer's microphone, USB, smart cards and serial ports: a certificate and a Microsoft account.
- A publicly trusted signing certificate: a cost.
- Windows Server with Remote Desktop licences, only if several desktops at once on one computer are wanted.

## Decisions already made

- Every release ships every app from one commit: website, Windows and Android. There are no users yet, so nothing is kept
  for older versions (December 27).
- Production deploys follow [deployment.md](deployment.md) under the owner's standing approval.
- Screens say only what a person needs: a label, and at most one line. What is shared, what is lost and what cannot be
  undone is always said (December 27).
- With trusted control, the owner's tools are set up once. The clipboard is automatic for the owner's own connection.
- Closing the Windows window sends it to the tray; Quit is in the tray menu.
- A terminal and a tunnel to a port, each after the one-time approval of each new browser or phone.
- Removing a computer works while it is offline, by the server's signed order only
  ([0081](decisions/0081-signed-removal.md)).
- A SYSTEM service is approved subject to its own security review. Services may send Ctrl+Alt+Del; uninstall restores the
  setting.
- Google: free push only. No Analytics, no paid products. No media is stored on the server.

## For whoever continues

- Work in a branch from `origin/main`; draft pull request; four checks (control-plane, native, android, security); merge.
- Release: website and server first, then the installers and the Android app, the manifest last; then a dated record at the
  top of [deployment.md](deployment.md).
- The test computer is the virtual machine BeaconLabVm, the test phone an Android emulator; both reach a local server
  started from `scripts/lab/`. Never type the owner's PIN or password, and never act in their Windows session.
- `ws` is pinned to 8.23.0 in `pnpm-workspace.yaml`: 8.23.1 failed four backend WebSocket tests.

## Working boundaries

Keep visible sharing, a single driver, Stop at the device, short leases, a fresh policy check at every reconnect and
protected-content handling. Never bypass Windows credentials, secure desktop rules, Android's lock or protected content.
Keep View on the shared server, independent databases and dedicated relay ownership. Read [security.md](security.md),
[architecture.md](architecture.md) and [workspace.md](workspace.md) before changing any of it.
