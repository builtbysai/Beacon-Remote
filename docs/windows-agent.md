# The Windows app

One signed installer puts three programs in `%LOCALAPPDATA%\Programs\Beacon Remote`: the host (`beacon-remote-host.exe`, the
window and tray), the agent (`beacon-remote-agent.exe`, the same library for commands and services) and the session helper
(`beacon-remote-session.exe`). What works is in [features](features.md); the lock screen is in
[the sign-in service](signin-authority.md).

- The computer's key is in `%LOCALAPPDATA%\BeaconRemote\identity.dpapi`, readable by this Windows user only.
- The host asks the server for work with a signed long poll and backs off when the network fails. Plain HTTP is allowed to
  this computer only. Windows' clock must be right for signed requests.
- The helper runs in a job that ends with the agent, so a crash cannot leave the screen shared. It releases held keys and
  stops capture when its lease lapses.
- Closing the window keeps Beacon in the tray. **Quit** is in the tray menu.
- Commands: `pair`, `run`, `forget`, `access`, `boot-status`, `signin-status`, `build-info`. Each prints its options.
- It never starts capture because a request arrived, never writes to a window with higher rights than its own, and never
  captures the secure desktop outside the sign-in service.

## One window

The host shows one window. The Windows sign-in settings are a page inside it (Back returns), and a second launch brings
the open window forward instead of showing a message box. The temporary support program is a separate mode for a
different person and keeps its own window.

During a session the same window is the only window ([ADR 0059](decisions/0059-host-window-owns-all-ui.md)). The
capture helper (`beacon-remote-session media-host`) is headless: it draws nothing and reports what the person must
decide and what is being shared as one JSON line per message on its stdout (at most 4 KiB: `prompt`, `withdraw`,
`state`, `ended`). The host reads them (`session_hub.rs`), shows them as a page inside its window (`session_view.rs`),
and writes the person's answers on the helper's stdin (`answer`, `stop`, `pause`, `mute`, `revoke-extras`, `send-file`,
`alive`). The helper's ordinary output goes to stderr, so the protocol channel carries nothing else. The wire format and
the helper's side are `ui_protocol.rs` and `ui_bridge.rs`.

Invariants, covered by `ui_bridge::tests` and `ui_protocol::tests`; the host only sends messages, the helper decides:

- An answer counts only for the one pending prompt id, only the first answer, only with `allow` true, before the
  deadline, while the request is still pending, the grant has not expired and the input desktop is the shared one.
  Anything else, including a forged or repeated id, declines.
- Decline is the default answer: it is the focused button. Escape or Enter with nothing focused declines and never
  stops sharing.
- A malformed or oversized line, end of input, or Stop fails closed and ends the session.
- Liveness lease: the host sends `alive` from its own UI thread; the helper ends if none arrives for 5 seconds (5 seconds
  of startup grace), so a hung or killed host cannot leave the screen shared. Run standalone with no host, requests
  decline and no session starts.
- Stop, Pause, Mute and turning off extras are never behind another click. The window stays on top while a request or
  share is open and cannot be closed or minimized then; the closing control is Stop sharing.
- One request at a time; a second is declined. The request screen shows who, what, View only or View and control, the
  optional file, recording and sound choices, Decline and Allow once, and no Stop because nothing is shared yet. Once
  allowed it becomes the sharing screen in place; more access asked during a share is shown under Stop.

The window's pages share `native_ui.rs`: one set of colours, sizes and drawn characters, light, dark and high contrast
([0029](decisions/0029-native-windows-ui.md)).

## Setting up and removing

- **Setup** is in [0074](decisions/0074-setup-in-one-go.md): one question in the installer, approval in the browser, and one
  administrator approval for unattended access. That one installs both services (`unattended-install`). **Repair service**
  brings both to the installed version (`unattended-repair`). An app update does not replace the services; the app says so and
  offers it.
- **Uninstall at the computer:** one question, then one approval: the uninstaller runs `cleanup-local`, which elevates
  once to `cleanup-all <owner SID>`, from the protected copy under Program Files when it is the same version. That
  removes every sign-in and boot install owned by this Windows user (old pairings and interrupted removals too; other
  users' installs are untouched) and, with the last installation on the computer, the certificate trust. The app, its saved sign-in and finally the uninstaller itself go (the
  last after the uninstaller has exited; folders only when empty). Its message boxes open in front.
- **Removed from the website:** nothing is asked at the computer. The host removes the per-user app as before, and
  each SYSTEM service removes itself when its heartbeat is answered with the server's signed removal order
  ([ADR 0081](decisions/0081-signed-removal.md)). No HTTP status ever triggers it. The service writes a marker first and
  carries on at its next start if it was interrupted; the sign-in service also removes the boot service of the same
  installation. The uninstaller waits for both, tells the server, and only then removes the last files.

## Building and trying it

```powershell
. ./scripts/Enter-Workspace.ps1
./scripts/Build-DevelopmentHost.ps1 -SignInMedia -RequireSigning
```

It needs committed native source, runs the native checks and writes the installer and the update package to `dist`.
`scripts/Test-Installer.ps1` tries install, upgrade, repair and removal in a throwaway profile without administrator rights.
Install a build with every pending change once, rather than one per fix: each service replacement is an administrator prompt.
