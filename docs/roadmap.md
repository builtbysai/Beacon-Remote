# Beacon Remote roadmap

Updated December 28, 2026, from the owner's product brief of that day. This is the one current plan. What exists and how
far it is proven is in [features](features.md); how to test is in [testing](testing.md); what is live is in
[deployment](deployment.md).

## Goal

A person reaches their own device quickly, does the task, recovers from a failure and disconnects safely: from a browser,
without cost, with sharing always visible. After a one-time setup the owner's computers answer from anywhere with one click,
locked or signed out included. The stretch goal for a keystroke to reach the picture is 25 ms on the same network.

Quality over feature count: finish and prove what exists before adding to it.

## Now: one release

Merged on December 28, not live yet: health and power (357), these documents (358), taking over from a vanished viewer
(359), empty files and full disks (360), staying online (361), owner removal with a signed completion (362), connection
details (363), a picture that gives way on a weak direct line (364), and saving to Google Drive (355), which stays
switched off.

1. One signed build from the merged commit; try it on the virtual PC.
2. Website and server, then the Windows and Android apps. Put a dated record in [deployment](deployment.md).

## What the owner does

| What                                                                                       | Why                                                        |
| ------------------------------------------------------------------------------------------ | ---------------------------------------------------------- |
| On the PC: Go online, let it uninstall, install the new release, approve it in the browser | It was removed from the account on December 28             |
| Sign in to Google once and save one file                                                   | Then Drive can be switched on                              |
| One session with a real phone: wake-up, Copy text, a crash report, losing Wi-Fi            | Accepts 354 and 359                                        |
| One real session with monitors, camera, sound, touch and sleep                             | Nothing in the live release is proven on a physical device |
| Look at the emails in Gmail and Outlook                                                    | Accepts the emails                                         |

## P0: working remote access

In this order. Effort: S up to a day, M a few days, L more.

| #   | Work                              | Status                | Next step                                                                                                                                 | Done when                                                                                              | Effort |
| --- | --------------------------------- | --------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ | ------ |
| 1   | Stay online                       | 361, merged           | Try the 30-second restart in an installed app                                                                                             | One broken answer or a crash never leaves a computer offline                                           | S      |
| 2   | Take over after a lost connection | 359, merged           | Unlocking within 15 s after the network returned failed once: find out why. Then Wi-Fi to mobile, sleep and browser crash on real devices | A new browser of the owner takes over at once; a revoked session never returns                         | M      |
| 3   | Files that always arrive          | 360, merged           | Resume a list and a phone's file after a drop, between running apps                                                                       | Equal checksums after a drop; conflicts, a full disk and Cancel are handled                            | M      |
| 4   | A new baseline                    | Not started           | Measure the release above on the virtual PC, then a real one                                                                              | Median and p95 for first picture, keystroke, reconnect, CPU, memory and bit rate; one viewer and three | S      |
| 5   | Adaptive picture                  | 364, merged           | Measure it on a weak direct line                                                                                                          | At 1 Mbit/s with 5 % loss the picture stays and input answers within a second                          | M      |
| 6   | Connection details                | 363, merged           | Compare it with the list on the right                                                                                                     | Route, delay, bit rate, loss, frames, decode time, last reconnect                                      | S      |
| 7   | One capture for several viewers   | Not started           | Decide the design after the baseline                                                                                                      | Three viewers cost under 1.3 times one; each keeps its own permission and quality                      | L      |
| 8   | Graphics card pipeline            | Partly built          | Use the baseline to find what is worth changing                                                                                           | Fewer copies and a safe fallback, shown by numbers                                                     | M      |
| 9   | Network process review            | Built, off by default | Security review                                                                                                                           | Reviewed, then on                                                                                      | M      |
| 10  | Input on real devices             | Tested by program     | Run the input matrix in [testing](testing.md)                                                                                             | Every row passes on a real PC and phone                                                                | S      |

## P1: daily use

| #   | Work                                                | Status                                                                                                      | Next step                                                                                                                                                           |
| --- | --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Files, Terminal and Health without the picture      | Not started                                                                                                 | Design a session with no capture and no encoder                                                                                                                     |
| 2   | Health and power                                    | 357, merged                                                                                                 | Sleep and temperature on a real PC; then say apart asleep, app not connected and off                                                                                |
| 3   | Answer a computer's prompts from the phone          | Decided December 28                                                                                         | Decision record: Windows and app prompts, a plain description and a snapshot; only a fresh tap by the owner, short expiry, logged; an alert goes away once answered |
| 4   | Alerts: finished transfer, back online, quiet hours | Offline and disk alerts exist, some new in 357                                                              | Add what is missing with one setting for each                                                                                                                       |
| 5   | Local-only access at home                           | Not started                                                                                                 | Decision record                                                                                                                                                     |
| 6   | Switching between devices, last view kept           | Partly built                                                                                                | List what is lost on a switch                                                                                                                                       |
| 7   | Family support: pointer and drawing                 | Support codes exist                                                                                         | Decision record                                                                                                                                                     |
| 8   | Travel mode                                         | Not started                                                                                                 | After P0 2 and 5                                                                                                                                                    |
| 9   | Virtual display; a window for each monitor          | Not started                                                                                                 | Check drivers and signing first                                                                                                                                     |
| 10  | Game controllers, keyboard shortcuts                | Not started                                                                                                 | Decision record                                                                                                                                                     |
| 11  | Crash reports from the phone                        | 354, draft                                                                                                  | One real phone                                                                                                                                                      |
| 12  | Save to Google Drive                                | 355, merged, switched off                                                                                   | One real save, then switch it on                                                                                                                                    |
| 13  | Administrator prompts for a person you allow        | Decided December 28: [0097](decisions/0097-administrator-prompts-for-a-person-you-allow.md) with its limits | Build it; on only after the security review of the sign-in worker                                                                                                   |

## P2: research first, each with its own plan and cost

- RDP, VNC or SSH through a gateway: the gateway would see the session, unlike a Beacon connection.
- Recovery below Windows: Intel AMT or the owner's own KVM.
- Native viewers; macOS, Linux, iPhone and iPad.
- A self-hosting kit; a relay near both ends or a second server costs money.
- A troubleshooting assistant, starting with fixed rules.
- More for small teams.
- Microphone, USB, smart cards and serial ports, and a publicly trusted certificate: signing costs money.
- Separate desktops for several people, only where Windows licensing allows it.

## Decisions already made

- Every release ships every app from one commit: website, Windows and Android. There are no users yet, so nothing is kept
  for older versions.
- No unexpected costs: free push, opt-in crash reports and the standard tier of Google Drive only. No Analytics, no paid
  monitoring ([0100](decisions/0100-no-google-performance-monitoring.md)). No media is stored on the server.
- Screens say only what a person needs. What is shared, what is lost and what cannot be undone is always said.
- A terminal and a tunnel come after the one-time approval of each new browser or phone.
- Closing the Windows window sends it to the tray; Quit is in the tray menu.
- Removing a computer works while it is offline, by the server's signed order only.
- A major redesign starts with three different directions to choose from.

## For whoever continues

- Work in a branch from `origin/main`; draft pull request; four checks (control-plane, native, android, security); merge.
- Website and server first, then the installers and the Android app, the manifest last; then a dated record at the top of
  [deployment.md](deployment.md).
- When a feature is proven or changes, change its row in [features.md](features.md). There is no second list.
- Never type the owner's PIN or password, and never act in their Windows session.
- `ws` is pinned to 8.23.0 in `pnpm-workspace.yaml`: 8.23.1 failed four backend WebSocket tests.
