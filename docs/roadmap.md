# Beacon Remote roadmap

Updated November 29, 2026. This is the one current plan. The previous, longer version (build logs, the November 27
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
| Monitors                   | Switch between monitors, including portrait (3 monitors checked)                                                                                                                                                                 |
| Pointer                    | Drawn by the viewer at the mouse, shape sent from the computer as a small PNG (checked)                                                                                                                                          |
| Latency                    | Keystroke to picture 270–300 ms on the lab's internet path; the computer's own part ~36 ms; 60 fps on the desktop                                                                                                                |
| Power                      | Restart from the web; Wake-on-LAN through another device on the network, now including the phone; Wake & connect in one click                                                                                                    |
| Android host               | Pairing, video, touch, typing, unattended connect, files on the Pixel; the lab app's accessibility check blocks control                                                                                                          |
| Security                   | Another user signing in (including Switch user) ends the connection with "Someone else signed in" and nothing reaches their desktop (owner-checked Nov 30); visible notice with Stop on every desktop; leases renewed every 15 s |

## In progress

1. **Faster Connect to picture**: wake requests are a long poll (PR #234, live with its installer `0ff334b`): a Connect
   reaches the computer in ~5 ms and the worker is ready ~0.5 s later; unlocked Connect to picture went from ~6.3 s
   to 5.2–5.8 s. What remains (~4.5 s, on every path) is the peer connection and the first frame: the worker starts
   capture only after signaling is ready, and the lab browser reaches it over the internet path. Next: log ICE and DTLS
   times in milliseconds, start capture while the connection is being set up, and send the first frame as soon as the
   media path is up.

## Next (solo)

In order. Each ends with a lab run or tests, then a PR, merge, and a production rollout where it changes something
shipped.

2. **Real wake test**: the laptop asleep, woken by the Pixel (needs the new phone build on the Pixel).
3. **Sharp text when the picture is still**: the last image is already re-sent at the frame rate when nothing changes;
   measure at the pixel level whether the graphics-card encoder sharpens it before changing rate control.
4. **Latency**: Nov 30 over the internet path on an unlocked Connect: 372 ms median keystroke to picture (47 ms round
   trip, browser jitter buffer 126 ms). The lab browser gathers only its default-route addresses even with --cable, so
   the direct path cannot be shown here; two computers on one home network share that route and pair directly. Next:
   time the remaining ~130 ms between key and picture; consider showing typed input immediately.
5. **All monitors at once** (today one at a time with a switch).
6. **Stage 4, privilege split**: move the network-facing WebRTC code out of the SYSTEM worker into a low-privilege
   broker ([ADR 0063](decisions/0063-system-session-attach-threat-model.md)).
7. **Android**: the lab app's accessibility check, then the lifecycle units (lock, network flaps, background, upgrade).
8. **Docs**: ADR 0068 is current through one process and the wake long poll (Nov 30), with the testing ledger; stage 4
   gets its own section when it starts.

## Needs the owner

- **A cold boot with automatic sign-in and lock** (Windows' "use my sign-in info"): restart and sign-out pass; this
  exact case is unverified.
- Physical checks when convenient: audio by ear, a wired Wake-on-LAN machine, screen reader.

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
