# Unattended owner access

Use the [current handoff](handoff-2026-11-27.md) for the lab build and device results.

November 15 checkpoint: matching guarded sign-in/handoff source was
published in #124 and the web/backend is deployed. Windows sign-in authority/
media remain disabled; signed native candidates await real device, boot, handoff
and lifecycle acceptance. The [completion tracker](history/completion-checklist.md)
supersedes the historical implementation statements below. The October 29 setup
record describes the original presence-only slice, not current source readiness.

Development on `codex/unattended-access`, October 29, 2026. Not deployed. Real
Windows service/reboot and physical-phone acceptance are release gates.
Current evidence is in [the October 29 validation record](history/validation-2026-10-29.md).
Follow-up readiness and re-pairing work is recorded in
[the October 30 validation record](history/validation-2026-10-30.md).

## Windows setup

Install and pair the host, then open **Unattended access** in the Windows host.

- **Set up desktop access only** starts Beacon when the paired Windows user signs in and lets the owner's
  Beacon account view and control that desktop without another Beacon prompt.
- **Set up desktop and Windows sign-in access…** is available in builds with sign-in media. It also installs and
  binds both Windows services with one administrator approval. Once the backend offers sign-in access, the viewer
  can reach the Windows password prompt and continue into the desktop. Windows still authenticates the user. If
  administrator approval is declined, desktop access stays enabled and sign-in setup can be retried.

Sharing stays visible. Use **Access** for attended access, trusted view-only access, file sending and remembered
helpers. The setup shortcuts leave the existing file and helper choices in place.

**Report boot status** configures presence only. The existing **Sign-in access** page shows local
service status and offers repair and disable. Boot presence and sign-in authority have separate checks. Ordinary
desktop access still requires a fresh interactive host heartbeat. Device acceptance is tracked in the
[current handoff](handoff-2026-11-27.md).

The web restart confirmation offers **Reconnect automatically when this computer
returns**. It waits up to ten minutes, detects a new signed host process or an
offline/online transition, then requests a fresh policy-authorized session. It
does not reuse the previous session or escalate a view session to control.
Cancel, navigation, sign-out or lowered/revoked access stop reconnect. For trusted control with sign-in access
configured, the viewer can reconnect to Windows sign-in before the desktop host returns. The wait is held only in
the open browser page.

**Turn off unattended** lowers local permission before contacting the server,
ends helpers using the old local policy, and removes the boot service with
Windows administrator approval. Uninstall removes that service before deleting
the per-user identity. Silent uninstall refuses when privileged service cleanup
is needed, preserving the files so interactive uninstall can finish. A remotely
revoked boot service stops reporting when it receives the signed-identity rejection.

For deliberate re-enrollment, revoke the computer in the workspace and stop its
host before running `forget`. That command first clears all local owner, helper
and file permissions, then removes this pairing's boot service before deleting
the identity. If Windows administrator cleanup is cancelled, the identity stays
available for another cleanup attempt and local permissions stay off. The next
pairing starts attended. Ordinary pairings without a boot service need no
administrator prompt to forget.

The service executable/public binding live beneath Program Files; the separate
DPAPI machine identity is beneath ProgramData with a protected SYSTEM and
Administrators ACL. Existing unexpected ACLs or reparse points are refused.
The service never launches a process or receives desktop tokens/commands.
Repair/update the service through local setup; ordinary host updates cannot
silently replace privileged service code.

## Android setup

Android 11 or later is required for the unattended source. Pair normally, enable
notifications and the Beacon accessibility service in Android Settings, then
choose **Enable unattended access** in Beacon. The setup screen explains that
the owner's account can see/control the unlocked phone and receive files. This
setting is separate from merely enabling accessibility. Guests/support codes
still require attended approval and Android's MediaProjection consent.

Unattended capture uses Android's documented accessibility screenshot API,
limited to approximately two frames per second and 720 pixels on the long edge.
It suits settings and administration, not video playback or audio. Rotation is
handled. Notifications must be enabled; sharing has persistent Pause and Stop.
No raw frames are saved or uploaded outside the authorized WebRTC session.
Secure content is refused, never captured around. Locking, stopping availability,
revoking accessibility/notifications or turning off unattended ends sharing.
After unlocking, a new authorized owner connection can be made without a prompt.
On older Android versions, use the existing attended path.

Both endpoints end unattended sessions after 30 minutes without user input or
file activity. Transport keep-alives do not extend that idle
window. Normal short authorization leases and immediate server revocation still
apply. Android outbound files, sound, full automation/UI-tree tooling and remote
Windows login are not part of this slice.

## Validation and remaining acceptance

Automated route tests exercise real PostgreSQL for boot binding, signatures,
replay, replacement, removal, revocation and isolation from desktop credentials.
Android tests protect the local/policy/owner permission intersection. Run the
normal root `pnpm check`, native checks and Android unit/lint/debug build. Use a
separate `_test` database. The generated Gradle build directories are excluded
from root formatting; source remains checked.

Before release, on a second Windows PC: install/pair, enable once, connect from
another network without an Allow dialog, transfer a file, lower access while
disconnected from the backend, verify Stop and held-input release, lock/unlock,
reboot before and after sign-in, and uninstall. Check service ACLs, key isolation,
tampered installation rejection and removal of service/key. Repeat on a real
Android phone: one-time setup, owner reconnect, guest consent, rotation, Pause,
Stop, permission revocation, protected content, lock/unlock and reboot. Record
network route, device/OS and actual results; do not substitute compilation or
emulator results for those checks.

Apply migrations 023 and 024 before a matching backend/web rollout. They are additive;
rollback may leave the unused table/column in place. Update the backend before
Windows hosts that emit the v2 signed process marker; roll those hosts back
before rolling back to an older backend. Keep the existing production
deployment unchanged until matching artifacts and acceptance are reviewed.
