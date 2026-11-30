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

| Area                       | State                                                                                                                                                                               |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Production                 | `6d9a7bd` (web) on the `53a2627` backend, with sign-in access and the one connection **on** (owner approved, Nov 29). Downloads: the sign-in build of `53a2627` and the Android app |
| One connection (ADR 0068)  | Lock screen → password → desktop on one connection: password to desktop 0.5–1 s, connect to picture ~5 s. A fresh sign-in after restart or sign-out stays on it (checked)           |
| Sign-in screen             | Reachable with nobody signed in, after a restart (3.6 s) and after sign-out; UAC prompts show in the view and can be declined (approve needs the owner's PIN)                       |
| Tools, one-time setup      | Files, clipboard (automatic for the owner), shared folder, printing, drop files on the picture: set up once with trusted control, never asked again                                 |
| Privacy and input blocking | Local screen blanked, local keyboard and mouse blocked; Ctrl+Alt+Del ends it (owner-checked)                                                                                        |
| Monitors                   | Switch between monitors, including portrait (3 monitors checked)                                                                                                                    |
| Pointer                    | Drawn by the viewer at the mouse, shape sent from the computer as a small PNG (checked)                                                                                             |
| Latency                    | Keystroke to picture 270–300 ms on the lab's internet path; the computer's own part ~36 ms; 60 fps on the desktop                                                                   |
| Power                      | Restart from the web; Wake-on-LAN through another device on the network, now including the phone; Wake & connect in one click                                                       |
| Android host               | Pairing, video, touch, typing, unattended connect, files on the Pixel; the lab app's accessibility check blocks control                                                             |
| Security                   | Another user signing in ends the connection and nothing reaches their desktop (checked); visible notice with Stop on every desktop; leases renewed every 15 s                       |

## In progress

1. **One path for every trusted connection (ADR 0068 stage 3).** Connect to an already-unlocked computer uses the same
   connection: the service starts a worker attached to the owner's desktop on a viewer's request. Server side checked
   (the lab server offers it); the laptop's service does not yet ask the server while signed in, diagnosis in
   progress. Then: the `--unlocked` lab run, the fresh sign-in run, a PR and a new production installer.

## Next (solo)

In order. Each ends with a lab run or tests, then a PR, merge, and a production rollout where it changes something
shipped.

1. **Publish a new production installer** with the merged worker fixes (fresh sign-in, pointer, portrait monitors) and
   stage 3.
2. **Clear ending when another account signs in**: the viewer says so at once instead of waiting on "Opening your
   desktop…".
3. **Real wake test**: the laptop asleep, woken by the Pixel (needs the new phone build on the Pixel).
4. **Sharp text when the picture is still**: a high-quality refresh after motion stops, as RDP keeps text crisp.
5. **Latency**: use the direct path when both ends share a network (the lab's browser only uses its default route);
   time the remaining ~130 ms between key and picture; consider showing typed input immediately.
6. **All monitors at once** (today one at a time with a switch).
7. **Stage 4, privilege split**: move the network-facing WebRTC code out of the SYSTEM worker into a low-privilege
   broker ([ADR 0063](decisions/0063-system-session-attach-threat-model.md)).
8. **Android**: the lab app's accessibility check, then the lifecycle units (lock, network flaps, background, upgrade).
9. **Docs**: ADR 0068 stages 3 and 4, the pointer and the fresh sign-in in the decision record; testing-remaining.

## Needs the owner

- **Approving a UAC prompt from the viewer**: it needs the owner's PIN (declining is checked).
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
