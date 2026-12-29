# Unattended owner access

How the owner sets up access that needs no approval on the device. The decision is
[ADR 0047](decisions/0047-unattended-owner-access.md); the lock screen is explained in
[the sign-in service](signin-authority.md), and how far each part is proven in [features](features.md).

## Windows setup

Install Beacon Remote and add the computer in the browser it opens
([ADR 0074](decisions/0074-setup-in-one-go.md)). The **Unattended** page then comes up by itself.

- **Turn on unattended access** lets the owner's own account view and control the computer without anyone there, and
  starts Beacon at Windows sign-in. In builds with sign-in media one administrator approval also installs both Windows
  services, so the viewer can reach the Windows password prompt, and lets Windows trust Beacon's certificate. Windows
  still authenticates the user. If the approval is declined, access after signing in to Windows stays on and
  **Finish setting up the Windows sign-in screen** retries the rest.

Sharing stays visible. Use **Access** for attended access, trusted view-only access, file sending and remembered
helpers. Setup leaves the existing file and helper choices in place.

**Show as online before anyone signs in to Windows** reports presence only; it gives no access. The **Sign-in screen
access** page shows local service status and offers repair and disable. What still needs a real device is in the
[testing queue](testing.md#real-device-queue).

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

Without more, the phone sends about three pictures a second, at most 1920 pixels on the long edge, from Android's
accessibility screenshots. That suits settings and administration. For smooth video the person allows Android's screen
capture once on the phone; its notification has a Turn off button. Nothing is saved, and sharing always shows Pause and
Stop. Protected content is refused, never captured around. Locking the phone, stopping availability, taking back
accessibility or notifications, or turning off unattended access ends sharing. After unlocking, the owner can connect again
without a question. Android 10 and older can only be shared with a question.

## Ending by itself

A phone ends an unattended session after 30 minutes without input or files. For a Windows computer the owner chooses 5, 15, 30 or
60 minutes, or never, on its page. Keep-alive messages do not count as use.
