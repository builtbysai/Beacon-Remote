# What Beacon Remote does

The one inventory: every feature, how far it is proven, and what is missing. Checked against the code on December 28,
2026 (`b5cf3bfc`, apps `a29207e0`). The order of work is in the [roadmap](roadmap.md), how to test in
[testing](testing.md).

**No feature has been verified on physical hardware in the current release.** The device results below are from older
builds, the newest of December 1, 2026. They show that the feature worked there, not that it works now.

| State         | Meaning                                                                       |
| ------------- | ----------------------------------------------------------------------------- |
| **Device**    | Live. Worked on a real computer or phone, in the older build and month named  |
| **Virtual**   | Live. Run end to end on the virtual PC or the emulator, never on real devices |
| **Automated** | Live. Covered by tests; no recorded run of the whole feature on any device    |
| **In a PR**   | Built, not live                                                               |
| **Missing**   | Not built                                                                     |

Code paths: `agent` = `apps/windows-agent/src`, `session` = `apps/windows-session/src`, `web` = `apps/web/src`,
`backend` = `apps/backend/src`, `android` = `apps/android-host/app/src/main/java/com/beaconremote/host`. Tests are beside
the code in Rust, and in each app's `test` folder otherwise.

## Connecting

| Feature                                                        | State                                   | Code                                                                   | Tests                                        | Still open                                                                            |
| -------------------------------------------------------------- | --------------------------------------- | ---------------------------------------------------------------------- | -------------------------------------------- | ------------------------------------------------------------------------------------- |
| Lock screen, password and desktop on one connection (0068)     | Device: lab laptop, Nov 30–Dec 1        | `agent/signin_media.rs`, `web/SignInView.tsx`                          | `signin-continuity`, browser `signin.mjs`    | Current release                                                                       |
| Administrator prompts and Switch user in the view              | Device: lab laptop, Nov 30              | `agent/signin_worker.rs`, `signin_attention.rs`                        | in `signin_worker.rs`                        | Current release                                                                       |
| Attended sharing with Allow, Pause and Stop (0013, 0059)       | Device: lab laptop Nov 26, Pixel Nov 19 | `session/ui_bridge.rs`, `android/ConsentActivity.kt`                   | `sessions`, `ConsentRequestDeliveryTest`     | Current release                                                                       |
| Direct connection, else the relay (0007, 0079)                 | Device: phone on mobile data, October   | `backend/relay.ts`, `web/connection-route.ts`                          | `relay`, `connection-route`                  | Lossy networks; change of network in the middle                                       |
| Reconnect after a drop or an app restart (0015, 0086)          | Virtual                                 | `backend/sessions.ts`, `web/reconnect.ts`                              | `viewer-reconnect`, `session-restart`        | Real Wi-Fi to mobile                                                                  |
| Take over your own abandoned session                           | Automated                               | `backend/sessions.ts` (`replaced`)                                     | `sessions`                                   | Wi-Fi to mobile, sleep and a browser crash on real devices                            |
| Wake a computer through another device (0042)                  | Automated                               | `backend/device-removal.ts`, `android/WakeNeighbour.kt`                | `wake-on-lan`, `WakeNeighbourTest`           | Needs a real computer with a network cable                                            |
| Wake a sleeping phone by push (0091)                           | Virtual                                 | `backend/push.ts`, `android/Push.kt`                                   | `push`                                       | A real phone asleep for an hour                                                       |
| Cable before Wi-Fi before a VPN (0123)                         | Device: lab laptop, Dec 30              | `session/road.rs`                                                      | in `road.rs`                                 | A docked computer with both                                                           |
| A laptop stays awake while used and says when it sleeps (0124) | Real, not live                          | `session/awake.rs`, `agent/signin_capture.rs`, `agent/availability.rs` | in `awake.rs` and `availability.rs`          | A desktop PC whose screen is off; battery                                             |
| The picture is no larger than the viewer shows it (0125)       | Built                                   | `agent/signin_gpu.rs`, `web/remote-input.ts`                           | in `signin_media.rs`, `remote-input-channel` | A real computer: sharpness and delay                                                  |
| "Go offline" holds for the whole computer (0126)               | Real, not live                          | `agent/offline.rs`, `agent/signin_endpoint.rs`                         | in `offline.rs`                              | A real computer locked and after signing out                                          |
| A desktop shortcut to one device, from its details             | Automated                               | `web/device-shortcut.ts`, `web/DeviceShortcut.tsx`                     | `device-shortcut`                            | The .url file (Beacon icon, Windows only) and a dragged link on Windows; a Mac; Linux |
| Restart and reconnect (0043, 0083)                             | Virtual                                 | `backend/device-removal.ts`, `web/restart-reconnect.ts`                | `remote-restart`, `restart-reconnect`        | A real cold boot                                                                      |
| Temporary support without installing (0038, 0040, 0106)        | Automated                               | `apps/windows-setup/src/support.rs`, `backend/support-links.ts`        | `support-links`, `support-workflow`          | A run with a second person's computer                                                 |
| Several people, one driver (0076)                              | Virtual                                 | `agent/signin_viewers.rs`, `backend/session-people.ts`                 | `session-people`                             | Real people                                                                           |
| One encoded picture for all who watch (0116)                   | Virtual, Windows and Linux              | `session/share.rs`, `session/adapt.rs`                                 | `share`, `adapt` (in the crate)              | A real PC with a graphics card                                                        |

## Picture and input

| Feature                                                      | State                                            | Code                                                   | Tests                            | Still open                                  |
| ------------------------------------------------------------ | ------------------------------------------------ | ------------------------------------------------------ | -------------------------------- | ------------------------------------------- |
| H.264 with the graphics card's encoder, else software        | Device: Intel Iris Xe, October                   | `session/encoder.rs`                                   | in `encoder.rs`                  | NVIDIA and AMD                              |
| Direct video path without a jitter buffer (0071)             | Device: lab laptop, Dec 1                        | `agent/signin_fast.rs`, `web/direct-video.ts`          | `direct-video`                   | Current release                             |
| Picture stays on the graphics card                           | Automated, off by default                        | `agent/signin_gpu.rs`                                  | in `signin_gpu.rs`               | A real graphics card                        |
| Quality that adapts                                          | Virtual                                          | `session/adapt.rs`, `agent/signin_rate.rs`             | in both files                    | A real weak line                            |
| Each monitor, or all in one picture (0041)                   | Device: lab laptop, Nov 30                       | `session/display_layout.rs`, `web/monitor-choice.ts`   | `displays`, `monitor-choice`     | Mixed scales, plugging in and out           |
| A window for each monitor (0122)                             | Virtual PC with one display, told as two, Dec 30 | `web/display-windows.ts`                               | `display-windows`                | Real monitors, mixed scales                 |
| One application window (0087)                                | Device: lab laptop, Dec 30                       | `agent/signin_window.rs`                               | in `signin_window.rs`            | A real computer                             |
| Mouse, keyboard, wheel                                       | Device: lab laptop, Nov 28                       | `agent/signin_input.rs`, `web/remote-input.ts`         | `remote-input`, `signin-input`   | The [input matrix](testing.md#input-matrix) |
| Physical keys, shortcuts, input method text, paste as typing | Automated                                        | `session/text_keys.rs`, `web/paste.ts`, `modifiers.ts` | `paste`, `modifiers`             | Real layouts, AltGr, dead keys, IME         |
| Touch                                                        | Device: Pixel, Nov 17                            | `web/touch-input.ts`, `android/TouchStream.kt`         | `touch-input`, `TouchStreamTest` | A phone controlling Windows                 |
| Pen with pressure, relative mouse                            | Automated                                        | `agent/signin_input.rs`                                | in `signin_input.rs`             | A real pen; a 3D game                       |
| Ctrl+Alt+Del                                                 | Device: lab laptop, Dec 30                       | `agent/sas_policy.rs`, `signin_attention.rs`           | in both files                    | A real computer                             |
| Privacy screen with local input blocked                      | Device: lab laptop, Dec 30, the cover            | `agent/signin_privacy.rs`, `session/local_block.rs`    | in both files                    | A real screen                               |

## Tools

| Feature                                                                    | State                                             | Code                                                                                                                  | Tests                                   | Still open                                                           |
| -------------------------------------------------------------------------- | ------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- | --------------------------------------- | -------------------------------------------------------------------- |
| Files and folders both ways, with a queue and checksums (0031)             | Device: Pixel Nov 17, lab laptop Nov 30           | `session/files_transport.rs`, `web/file-transfer.ts`                                                                  | `file-transfer`, `file-copy`            | Current release; 1 GB with a cut                                     |
| Resume a file after a drop                                                 | Device: lab laptop, Dec 30                        | `session/files_transport.rs`, `web/file-transfer.ts`                                                                  | `file-transfer`                         | A real drop on a phone                                               |
| Clipboard: text, formatted text, pictures, files (0053, 0060)              | Text on the lab laptop, Dec 30; the rest virtual  | `session/clipboard.rs`, `web/clipboard-client.ts`                                                                     | `clipboard-client`, `clipboard-formats` | Real apps on real devices                                            |
| Shared folder, read only (0072)                                            | Virtual                                           | `session/cloud_folder.rs`, `web/folder-share.ts`                                                                      | `folder-share`                          | Writing back                                                         |
| Printing on a printer there                                                | Automated                                         | `session/print_session.rs`, `web/print-client.ts`                                                                     | `print-client`                          | A real printer                                                       |
| Sound from the computer or phone (0044, 0054)                              | Device: lab laptop, Dec 30                        | `session/audio.rs`, `android/SoundCapture.kt`                                                                         | `sound-player`                          | Listening on a real device                                           |
| Camera of this device over there (0073)                                    | Device: lab laptop, Dec 30, test picture          | `apps/windows-camera`, `web/camera-sender.ts`                                                                         | `camera-sender`                         | A real camera in a real call                                         |
| Recording, kept only by the viewer (0033)                                  | Virtual                                           | `web/playback.ts`                                                                                                     | `playback`                              |                                                                      |
| Terminal as the signed-in owner (0080)                                     | Device: lab laptop, Dec 30                        | `session/terminal_transport.rs`, `web/terminal-client.ts`                                                             | `terminal-client`                       | Runs beside a picture, so it needs a line that carries both          |
| Check: what is wrong with a Windows computer, and three fixes (0118, 0121) | Findings on the lab laptop, Dec 30; fixes virtual | `session/check.rs`, `session/check_fix.rs`, `web/check-client.ts`                                                     | `check-client`                          | Real drives, printers, Wi-Fi                                         |
| Why a computer is gone, seven days (0117)                                  | Virtual                                           | `backend/timeline.ts`, `web/timeline.ts`                                                                              | `timeline`                              | Sleep and a pulled plug on a real PC                                 |
| Files and folders straight between two devices (0119)                      | Lab laptop with the virtual PC, Dec 30            | `agent/copies.rs`, `session/device_copy.rs`, `session/copy_folder.rs`, Android `Copies.kt`, `backend/device-links.ts` | `device-copies`, `device-links`         | Two real computers in two networks; real phone; sending from Android |
| Go on with a computer on another device (0120)                             | Virtual                                           | `backend/signin-authority.ts`, `web/SignInView.tsx`                                                                   | `signin-authority`                      | A real phone and PC                                                  |
| SSH to another device from the terminal (0113)                             | Virtual                                           | `web/SshForm.tsx`, `web/ssh-targets.ts`                                                                               | `ssh-targets`                           | A login on a real device                                             |
| VNC to another device, in the page (0114)                                  | Virtual                                           | `web/VncPanel.tsx`, `web/page-port.ts`                                                                                | `page-port`                             | A real VNC server; a phone                                           |
| Tunnel to a port (0082)                                                    | Virtual                                           | `agent/tunnel_client.rs`, `android/PortTunnel.kt`, `android/TunnelPageActivity.kt`, `session/port_transport.rs`       | `port-tunnels`                          |                                                                      |
| Pointing and drawing on a shared Windows screen (0108)                     | Virtual                                           | `session/pointer.rs`, `web/pointing.ts`                                                                               | `pointing`                              |                                                                      |
| Connections from the own network only (0109)                               | Virtual                                           | `session/home.rs`, `agent/signin_endpoint.rs`                                                                         | `home`, `own-network`                   |                                                                      |
| Less data on a limited line (0110)                                         | Virtual                                           | `agent/signin_media.rs`, `web/less-data.ts`                                                                           | `less-data`                             |                                                                      |
| Text chat                                                                  | Automated                                         | `android/Chat.kt`, `web/SupportSessionPanel.tsx`                                                                      | `support-workflow`                      |                                                                      |
| Copy text from a picture of the phone (0092)                               | Virtual                                           | `android/ReadTextActivity.kt`                                                                                         | `ReadTextTest`                          | A real phone                                                         |
| Connection figures: route, delay, frames, loss                             | Virtual                                           | `web/LiveView.tsx`, `web/video-performance.ts`                                                                        | `video-performance`, `session-quality`  | A real session                                                       |
| Troubleshooting: what is wrong and what to do, by fixed rules              | Virtual                                           | `web/trouble.ts`, `web/useLineTrouble.ts`                                                                             | `trouble`                               | A real weak line                                                     |

## Accounts, trust and alerts

| Feature                                                    | State     | Code                                                                 | Tests                              | Still open                                         |
| ---------------------------------------------------------- | --------- | -------------------------------------------------------------------- | ---------------------------------- | -------------------------------------------------- |
| Passkey, emailed link, password, two-step codes (0075)     | Virtual   | `backend/sign-in-methods.ts`, `mfa.ts`                               | `sign-in-methods`, `mfa`           |                                                    |
| Google sign-in                                             | Automated | `backend/google.ts`                                                  | `sign-in-methods`                  | One real sign-in                                   |
| Add a device by one address or QR code (0088)              | Virtual   | `backend/device-pairing.ts`, `web/AddDevice.tsx`                     | `device-pairing`, `pairing-link`   | A real new device                                  |
| The computer proves itself to the browser (0061)           | Virtual   | `web/peer-trust.ts`, `android/PeerProof.kt`                          | `peer-trust`, `PeerProofTest`      |                                                    |
| The computer approves each browser (0078)                  | Virtual   | `backend/viewer-browsers.ts`, `agent/signin_viewers.rs`              | `viewer-browsers`, `viewer-key`    |                                                    |
| "Without asking" only for a known browser (0112)           | Virtual   | `agent/known_browsers.rs`, `session/media.rs`, `UnattendedAccess.kt` | `known_browsers`, `relationships`  | A real PC and phone                                |
| Permissions per person and per tool (0077, 0083)           | Virtual   | `backend/session-permissions.ts`                                     | `session-permissions`              |                                                    |
| Teams (0037)                                               | Automated | `backend/team.ts`                                                    | `team`                             |                                                    |
| Notes, tags, favourites, groups                            | Virtual   | `web/address-book.ts`                                                | `address-book`, `machine-groups`   |                                                    |
| End after idle time                                        | Virtual   | `backend/sessions.ts`                                                | `access-policy`                    |                                                    |
| History, activity log and warnings (0089, 0093)            | Virtual   | `backend/event-log.ts`, `sign-in-warnings.ts`                        | `event-log`, `history`             |                                                    |
| Alerts on the website, by email and on phones (0090, 0094) | Virtual   | `backend/notifications.ts`, `phone-alerts.ts`                        | `notifications`, `phone-alerts`    | Real Gmail and Outlook; a finished transfer        |
| Questions on a computer told to the phone and bell (0103)  | Virtual   | `signin_prompt.rs`, `questions.rs`, `backend/prompts.ts`             | `prompts`                          | A real phone                                       |
| Health with an almost-full alert; lock, sleep and sign out | Virtual   | `agent/health.rs`, `backend/health.ts`                               | `health-and-power`                 | Sleep on a real computer                           |
| Linux computers with X11, always asking (0115)             | Virtual   | `apps/linux-host`, `session/linux/`                                  | in each file, `linux` in CI        | A real Linux PC                                    |
| Android crash reports, off until switched on               | Automated | `android/CrashReports.kt`                                            | `CrashReportsTest`                 | A real crash on a real phone                       |
| Signed updates, install and removal (0028, 0074, 0081)     | Virtual   | `agent/update.rs`, `removal.rs`, `apps/windows-setup`                | in each file, `Test-Installer.ps1` | A real computer; self-signed certificate; rollback |
| Your own server ([guide](self-hosting.md))                 | Virtual   | `deploy/self-hosted`                                                 | `stun.test.ts`                     | A server on the internet with its own domain       |
| View-only access for an AI tool (0046)                     | Automated | `tools/mcp`                                                          | `tools/mcp/test`                   |                                                    |

## Built, not live

| Feature                                             | Where                                      | Before it goes live                        |
| --------------------------------------------------- | ------------------------------------------ | ------------------------------------------ |
| Save files to the person's own Google Drive         | Live, on since December 29                 | A large file and a folder                  |
| Sandboxed network process (0069)                    | `agent/broker*.rs`, switched off           | A security review                          |
| Administrator prompts for a person you allow (0097) | Built, `PERSON_ADMINISTRATOR_ENABLED` off  | An independent security review             |
| Let a terminal finish its work (0080, item 9)       | Server and page; computer side in progress | The Windows side, proven on the lab laptop |
| Stay reachable while plugged in (0127)              | Server and page; computer side in progress | The Windows side, proven on the lab laptop |

## Missing

- Local-only access when the internet or the server is down.
- A virtual display for a computer without a monitor.
- Game controllers.
- H.265, AV1, 4:4:4 colour, 120 Hz, HDR.
- A native viewer; iPhone or iPad as anything but a browser; macOS computers; Linux on Wayland, on ARM or without asking (0066, 0115).
- Microphone of this device over there, USB, smart cards, serial ports: these need signed drivers.
- RDP in the page; Intel AMT.

## Compared with others

No claim of being ahead is made here. A comparison needs the same task on the same hardware and network, or the
vendor's own current documentation, with the date. The last reading of RustDesk's settings pages was on December 25, 2026,
partly from a summary; the older RDP and VNC audit is in git history before this page (`docs/rdp-vnc-parity-roadmap.md`).
