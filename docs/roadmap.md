# Beacon Remote roadmap

Updated November 30, 2026. This is the one current plan. The previous, longer version (build logs, the November 27
review table, older milestones) is kept in [history](history/roadmap-2026-11-29-before-cleanup.md); earlier plans are in
[roadmap history](history/roadmap-history.md). Do not copy status from history without checking it.

Source and CI do not prove device, boot, privacy or network acceptance: "checked on the laptop" below means a recorded
lab run (`scripts/lab/e2e.mjs`) on the Surfiena lab laptop, and "owner-checked" means the owner looked at the device.

## Goal

After a one-time setup, the owner's trusted computers are reachable from anywhere with one click and one connection:
from a powered-off or locked computer, through the Windows password prompt, onto the desktop, with the pointer,
keyboard, files, clipboard, printing and monitors behaving as if local, and nothing to approve again.

## Where it stands

| Area                       | State                                                                                                                                                                                                                            |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Production                 | `0ff334b` (one process, wake by long poll), with sign-in access and the one connection **on** (owner approved, Nov 29). Downloads: the sign-in build of `0ff334b` and the Android app                                            |
| One connection (ADR 0068)  | One process for everything: lock screen → password → desktop, unlocked Connect, fresh sign-in and Switch user all stay on one connection (password to desktop 0.6 s; checked Nov 30). No handoff to a second connection          |
| Sign-in screen             | Reachable with nobody signed in, after a restart (3.6 s) and after sign-out; UAC prompts show in the view, can be declined, and approved with the owner's own PIN typed in the viewer (owner-checked)                            |
| Tools, one-time setup      | Files, clipboard (automatic for the owner), shared folder, printing, drop files on the picture: set up once with trusted control, never asked again                                                                              |
| Privacy and input blocking | Local screen blanked, local keyboard and mouse blocked; Ctrl+Alt+Del ends it (owner-checked)                                                                                                                                     |
| Monitors                   | Switch between monitors, including portrait, and all monitors at once in one picture laid out as Windows arranges them (3 monitors, checked Nov 30)                                                                              |
| Pointer                    | Drawn by the viewer at the mouse, shape sent from the computer as a small PNG (checked)                                                                                                                                          |
| Latency                    | Keystroke to picture 270–300 ms on the lab's internet path; the computer's own part ~36 ms; 60 fps on the desktop                                                                                                                |
| Power                      | Restart from the web; Wake-on-LAN through another device on the network, now including the phone; Wake & connect in one click                                                                                                    |
| Android host               | Pairing, video, touch, typing, unattended connect, files on the Pixel; the lab app's accessibility check blocks control                                                                                                          |
| Security                   | Another user signing in (including Switch user) ends the connection with "Someone else signed in" and nothing reaches their desktop (owner-checked Nov 30); visible notice with Stop on every desktop; leases renewed every 15 s |

## Handoff for the next agent

Kept current as work lands, so a new session can continue without the chat history.

- **Working copy:** this repository's checkout under `D:/Dev`; for Remote, a scratch worktree has been used
  (`D:/Dev/scratch/br-deploy-note`). Start every change on a new branch from `origin/main`, then PR, wait for the four
  CI checks (control-plane, native, android, security), and merge with `gh pr merge N --merge` (the repository does not
  allow auto-merge; a branch behind `main` must be updated first).
- **Production:** the owner has given standing approval to deploy (November 29). Follow [deployment.md](deployment.md)
  exactly: backup service first, `git archive` the merge commit into a new release folder, rewrite
  `compose.release-images.json` from the current one (keeps `CONSOLE_CONTINUITY_ENABLED`), build, tag
  `rollback-<old>`, stop backend, migrate, verify, up, check `/health` `/ready` and the health dry run, repoint
  `current` and `DEPLOYED_RELEASE`, then add a dated record at the top of deployment.md. Downloads: build with
  `scripts/Build-DevelopmentHost.ps1 -SignInMedia -RequireSigning` (never redirect its output in Windows PowerShell),
  `scripts/publish-download.mjs`, keep the previous manifest as `manifest.json.<old8>`, write the manifest last.
  Publish an installer only after the lab laptop has run it (single-monitor lock → desktop at least).
- **Lab:** `scripts/lab/` (tunnel keeper, `lab-development.ts` test server, `Invoke-LabCycle.ps1`, `e2e.mjs` and its
  flags). The test account is BeaconTest; `e2e.mjs` types its password only when Windows has its tile selected. The
  owner's own account is on the same laptop: never type the owner's PIN or password, and never act in their session.
- **In flight:** nothing half-done in code. All monitors at once (`0dc7048`) and the first-picture keyframe fix passed on
  the lab laptop, which has three monitors attached (an SSH session reports one screen; ask the viewer, `--monitors`).
- **Lab measurements:** `e2e.mjs --timeline` (Connect to picture, step by step), `--latency` (keystroke to picture),
  `--sharpness` (crispness of a still screen over 8 s), `--monitors` (each monitor, then all).
- **Next to build:** the items under "Next (solo)" below, in order.

## Testing queue

Built and unit-tested, waiting for a device run. Each line says what to run and what passing looks like; record the
result in [testing-remaining.md](testing-remaining.md) and move the item up into "Where it stands".

| What                         | Needs                                      | Run and expect                                                                                      |
| ---------------------------- | ------------------------------------------ | --------------------------------------------------------------------------------------------------- |
| Cold boot, automatic sign-in | The owner's OK to restart the laptop       | `shutdown /g` with BeaconTest signed in; Connect reaches its desktop on one connection              |
| Pixel wakes the laptop       | The new phone build installed on the Pixel | Laptop asleep; Wake from the phone; the laptop answers Connect                                      |
| Sharp still text             | BeaconTest on the console                  | After the quality refresh is built: `e2e.mjs --unlocked --sharpness` rises once the screen is still |
| Physical checks              | The owner at the laptop                    | Audio by ear, a wired Wake-on-LAN machine, a screen reader                                          |

## Next (solo, coding first)

In order. Each ends with tests (and a lab run when the lab is free; otherwise it joins the testing queue), then a PR,
merge, and a production rollout where it changes something shipped.

1. **Faster Connect to picture**: wake requests are a long poll (PR #234), and a fresh hardware encoder now starts
   with a keyframe (its own first keyframe went out with its proof-of-life frames, so the browser waited ~2.4 s for the
   next one). Lab laptop, `e2e.mjs --timeline`: unlocked Connect to picture 3.2 s (from ~6.3 s), locked 4.7 s. Of the
   3.2 s: ~1.1 s until the browser's peer exists (lease, worker start), ~1.1–1.3 s ICE and DTLS over the internet
   path, ~0.6 s capture and encoder start (capture deliberately waits for the authenticated peer), ~0.1 s decode. Next
   candidates: start the encoder (not capture) before the peer connects, and send the lease with the wake.
2. **Latency**: keystroke to picture over the lab's internet path, unlocked Connect: 304 ms median, p90 337 ms (Nov 30,
   with the keyframe fix; was 372 ms), 49 ms round trip, browser jitter buffer 86 ms although the page asks for zero
   playout delay. The lab browser gathers only its default-route addresses, so the direct path cannot be shown here.
   Next: pace large frames instead of sending them in one burst (bursts inflate the jitter buffer), and add RTCP
   feedback (NACK, PLI) so a lost packet is recovered instead of waiting for the next keyframe.
3. **Sharp text when the picture is still**: measured Nov 30 (`--sharpness`): after a change, the shown picture's
   crispness stays flat (10.2–11.0) for 8 s, so the encoder does not refine a still screen by itself. Next: after ~0.5 s
   of stillness, encode one refresh at a much higher bitrate (a keyframe), then return to the normal rate.
4. **Stage 4, privilege split**: move the network-facing WebRTC code out of the SYSTEM worker into a low-privilege
   broker ([ADR 0063](decisions/0063-system-session-attach-threat-model.md)); write its decision record first.
5. **Android**: the lifecycle units (lock, network flaps, background, upgrade); the lab app's accessibility check is in
   the testing queue.

## After that

Roughly in this order; each needs its own decision record first.

1. **Release readiness**: a publicly trusted code-signing certificate (or MSIX/Store) so installs need no trust script;
   automatic updates by default with rollback; one guided first-run setup with ready/not-ready checks; an independent
   security review of the SYSTEM worker, the relay and the server.
2. **Feel and quality**: a native viewer for Windows and macOS (lower latency, every shortcut); H.265/AV1 and 4:4:4
   text; sound both ways for trusted connections and microphone redirection.
3. **Reach**: macOS and Linux hosts ([ADR 0066](decisions/0066-hosting-beyond-windows-and-android.md)), an iPhone/iPad
   viewer, a one-step self-hosted server and relay.
4. **Beyond one owner**: teams, roles, access requests and audit export
   ([ADR 0065](decisions/0065-organization-roles-policy-and-audit.md)); passkeys and single sign-on; support links with
   hand-over between technicians.
5. **Agent control**: scoped, revocable access for an AI agent (pointer, keyboard, UI tree, files) with receipts and an
   instant Stop ([ADR 0064](decisions/0064-semantic-ui-targets-for-agents.md)); Motive integration.

The detailed capability backlog and the comparison with RDP, VNC and the other tools is
[rdp-vnc-parity-roadmap.md](rdp-vnc-parity-roadmap.md).

## Decisions already made

- The one continuous connection is on in production (owner, Nov 29); production deploys follow
  [deployment.md](deployment.md) (backup first, rollback tags, health checks) under the owner's standing approval.
- With trusted control, the owner's tools (files, clipboard, shared folder, printing) are a one-time setup.
- Services may send Ctrl+Alt+Del (`SoftwareSASGeneration`, services bit only); uninstall restores the previous value.
- Clipboard writing in both directions; automatic for the owner's own trusted connection unless they chose Off.
- A privileged SYSTEM service is approved subject to its own security review; USB and microphone redirection are
  approved, each with its own consent and revocation rules.
- No server media storage, and no terminal or general privileged-command surface.

## Working boundaries

Keep visible sharing, single-controller authority, local revoke, short leases, fresh-policy reconnect and
protected-content handling. Never bypass Windows credentials, secure desktop rules, Android lock/PIN or protected
content, and never type the owner's PIN or password. Keep View on the shared VM, independent databases and dedicated
relay ownership. Read [security.md](security.md), [architecture.md](architecture.md) and [workspace.md](workspace.md)
before implementation.

## Sources of truth

[deployment.md](deployment.md) (what is live) · [testing remaining](testing-remaining.md) (next test units) ·
[RDP/VNC parity plan](rdp-vnc-parity-roadmap.md) · [ADR 0068](decisions/0068-one-continuous-console-connection.md) ·
[sign-in authority](signin-authority.md) · [windows agent](windows-agent.md) · [completion checklist](history/completion-checklist.md)
(evidence) · [roadmap history](history/roadmap-history.md)
