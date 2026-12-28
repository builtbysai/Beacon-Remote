# Beacon Remote roadmap

Updated December 28, 2026, from the owner's product brief of that day. This is the one current plan. What exists and how
far it is proven is in [features](features.md); how to test is in [testing](testing.md); what is live is in
[deployment](deployment.md).

## Goal

A person reaches their own device quickly, does the task, recovers from a failure and disconnects safely: from a browser,
without cost, with sharing always visible. After a one-time setup the owner's computers answer from anywhere with one click,
locked or signed out included. The stretch goal for a keystroke to reach the picture is 25 ms on the same network.

Quality over feature count: finish and prove what exists before adding to it.

## Next, in order

Effort: S is up to a day, M a few days, L more. "Real device" means the owner's part is needed to accept it.

| #   | Work                                             | Why                                                                  | Done when                                                                                                               | Effort, risk                        |
| --- | ------------------------------------------------ | -------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| 1   | Release health and power (PR 357)                | See and fix a computer without connecting                            | Live; sleep tried on a real computer                                                                                    | S, low                              |
| 2   | A new baseline of the current release            | Every number and device result is from an older build                | Median and p95 for first picture, keystroke, reconnect, CPU, memory and bit rate, one viewer and three; recorded        | S on the virtual PC; real device    |
| 3   | Direct connections adapt their picture           | A weak direct line is filled by the picture; only relayed ones adapt | At 1 Mbit/s with 5 % loss the picture stays and input answers within a second                                           | M, medium: touches every connection |
| 4   | Recovery after a crash or a change of network    | A crashed viewer must not lock its owner out                         | A new browser of the owner takes over at once; Wi-Fi to mobile, sleep and restart pass; a revoked session never returns | M, medium                           |
| 5   | Files that always arrive                         | A document must not be stranded midway                               | A list resumes after a drop with equal checksums; empty files, name conflicts, a full disk and Cancel are handled       | M, low                              |
| 6   | Work without the picture                         | Get a file, open a terminal, restart a service from a phone          | Files, Terminal and Health open with no capture and no encoder running; a terminal opens at 128 kbit/s                  | L, medium: a new kind of session    |
| 7   | Connection details                               | "Why is it slow?" needs an answer                                    | One panel: route, delay, bit rate, loss, frames, decode time, last reconnect; a copy without private data               | S, low                              |
| 8   | One capture for several viewers                  | Three viewers cost three encoders                                    | Three viewers cost under 1.3 times one; each keeps its own permission and quality                                       | L, high                             |
| 9   | Security review of the sandboxed network process | It lowers what an attacker could reach                               | Reviewed, then on by default                                                                                            | M, high                             |

### Where each stands (December 28, 19:40 UTC)

Nothing below is merged or live. The owner has not yet answered whether to merge and release them together.

| Pull request         | Done                                                                                  | Left                                                                                             |
| -------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| 357 health and power | Built; checks pass; tried on the virtual PC                                           | Sleep and graphics temperature on a real computer                                                |
| 358 these documents  | Checks pass                                                                           | Small conflicts with 357: roadmap, features, five decision records                               |
| 359 item 4, recovery | A viewer that vanished can be replaced after 12 s; server tests pass                  | A real phone and a real network loss; Wi-Fi to mobile                                            |
| 360 item 5, files    | Empty files both ways; no space is said first; checks pass                            | A transfer between two running apps; a really full disk; equal checksums for a list after a drop |
| 361 stay online      | One broken answer no longer ends the connection; the notice no longer hides "offline" | Its last check; the 30-second restart in the app window; an installed build                      |
| 354 crash reports    | Built                                                                                 | A real phone                                                                                     |
| 355 save to Drive    | Built                                                                                 | One real save with the owner signed in; then merge main into it                                  |

Next step after the answer: merge, one signed build from the merged commit, the virtual PC, then website, server and
apps together. Then item 2.

Also open: answering a computer's prompts from the owner's phone (Allow and Deny, only by a fresh tap). Not started: the
owner still has to say whether it covers only Windows and app prompts.

## After that

Each needs a decision record first: local-only access on the home network; a virtual display; monitors in windows of
their own; pointing and drawing for support; game controllers; H.265 or AV1 where the browser and card support it.

## Needs a decision by the owner, because of cost or reach

- Administrator prompts for a person you allow ([0097](decisions/0097-administrator-prompts-for-a-person-you-allow.md)):
  designed, not built. It gives that person everything the owner can do on that computer.
- A publicly trusted signing certificate, or driver signing for microphone, USB, smart cards and serial ports.
- A relay near both ends, or a second server.
- RDP, VNC or SSH through a gateway: the gateway would see the session, unlike a Beacon connection.
- macOS, Linux and native viewers; Intel AMT; a troubleshooting assistant; more for teams.

## Waits for the owner

- A phone: wake-up, Copy text, crash reports. Then set the test computer back to asking for each connection.
- Google: one sign-in, and one save to Drive.
- A real session with monitors, a camera, sound and touch; the emails in Gmail and Outlook.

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
