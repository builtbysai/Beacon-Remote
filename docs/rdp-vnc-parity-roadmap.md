# Beacon Remote against RDP, VNC and the remote-desktop apps

Updated December 1, 2026. Where Beacon stands against Microsoft RDP, VNC products (RealVNC, TightVNC) and the remote
desktop apps (AnyDesk, TeamViewer, Parsec), what is missing, and the plan to close each gap so that Beacon is better,
not only level. The order of work is in the [roadmap](roadmap.md); the November 17 audit this replaces is in
[history](history/rdp-vnc-parity-audit-2026-11-17.md).

Comparison rule: the same task, hardware, network and display arrangement on both sides, measured, not assumed.
Windows Home cannot host RDP, so RDP comparisons use a Pro or Server computer. Parity means the same capability, not
the same wire protocol.

## Where Beacon is ahead

| Area                    | Beacon                                                                                  | The others                                                                                 |
| ----------------------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Lock screen to desktop  | One connection from the sign-in screen onto the desktop; password to desktop 0.6–1 s    | RDP opens a separate logon session; the apps show the console but reconnect around sign-in |
| Wake and connect        | One click; wakes through another device on the network, including the phone             | RDP needs a separate Wake-on-LAN tool; AnyDesk needs a second AnyDesk on the network       |
| Reach                   | Any browser, any network, no VPN or open port                                           | RDP needs a VPN or gateway; the apps need their own client                                 |
| Phone as a host         | Unattended owner access to an Android phone                                             | RDP and VNC: none                                                                          |
| Another user signing in | The connection ends with "Someone else signed in" and nothing of their desktop is shown | Not a defined behaviour in the others                                                      |

## Level

Switching monitors and all monitors in one picture; the desktop at its own resolution (up to 4K); the pointer drawn
by the viewer at the mouse; privacy mode (local screen blanked, local input blocked); UAC prompts and Ctrl+Alt+Del;
files, shared folder and printing set up once; clipboard text both ways.

## Behind, and the plan for each

### Latency

Now: keystroke to picture 270 ms on the lab's internet path (the computer's own part ~36 ms); RDP and Parsec on a LAN
manage tens of ms. Plan: [ADR 0071](decisions/0071-latency-budget-and-direct-video.md): 25 ms on the same network and
the network round trip + 20 ms over the internet, by taking the direct path, a relay near both ends when it can't be
direct, a host part under 10 ms, a direct video path in the browser (WebCodecs, no jitter buffer) and later a native
viewer. Better than: the apps over the internet, where Beacon's direct path and no-buffer playback beat their
relayed, buffered video.

### Clipboard formats

Now: text both ways on Windows; the phone and the browser already handle images and HTML. Missing on Windows: images,
formatted text (HTML and RTF) and files. Plan: Windows reads and writes `CF_UNICODETEXT`, `HTML Format`, `CF_DIBV5`/PNG
and `CF_HDROP`; a copied file travels on the files channel and is put on the other side's clipboard as a file when it
arrives, with the files channel's size limits and a message for anything refused. Browser side: the async clipboard
API for text, HTML and PNG, and paste events for files. Same modes and local approval as
[ADR 0060](decisions/0060-windows-clipboard-modes.md). Better than: RDP, which drops large files silently and has no
per-direction switch.

### Drive mapping

Now: a shared folder and a file list, not a drive. Plan: a folder the owner picks on the viewer's computer appears on
the remote computer as a drive letter. The remote side is a Windows Cloud Files sync root (the same built-in mechanism
OneDrive uses, no driver to install) that fetches file contents on demand over the files channel, given a drive letter.
The viewer side reads and writes the picked folder through the browser's File System Access API (Chrome and Edge; other
browsers get the current file list). Writes go back as they are made; a disconnect leaves files that were not fetched
as placeholders. Better than: RDP drive redirection, which is slow over the internet because it fetches everything
eagerly; here only opened files move.

### Sound

Now: the computer's sound for attended sessions (ADR 0044), not yet checked by ear; the phone's microphone and talking
through the phone (ADR 0057, 0058). Missing: sound for the owner's trusted connections, the viewer's microphone on the
computer. Plan: trusted owner sound on by default with a switch, low-latency Opus at 20 ms frames, kept in sync with
the picture. The viewer's microphone on Windows needs a virtual microphone device, and Windows only allows that with a
signed audio driver, so it waits for driver signing (below). Better than: the apps' default sound, by following the
default device when it changes and never playing the remote sound locally while privacy mode is on.

### Devices

Now: printing. Missing: webcam, microphone, USB, smart cards, serial ports.

- **Webcam:** Windows 11 can create a virtual camera from an app (`MFCreateVirtualCamera`), no driver, so the viewer's
  camera can appear on the remote computer. Build first.
- **Microphone, USB, smart cards, serial:** each needs a kernel or user-mode driver that Windows loads only when it is
  signed through Microsoft's attestation signing, which needs an EV code-signing certificate and a Partner Center
  account. That is an owner decision and a cost; until then these are designed, not built.
- **Better than:** a per-device allow list and its own consent and Stop for each device, which RDP does not have.

### Independent sessions

Now: one shared console, which is the point of Beacon's own-computer model. Missing: a second user working while the
console is in use, RemoteApp-style single applications, and reattaching to a disconnected session.

- **Single application windows:** stream just one window (Windows Graphics Capture of a window), with input limited to
  it. Works on every Windows edition, needs no licence. Build first.
- **Several desktops at once on one computer:** Windows 10/11 allow one interactive user at a time; changing that means
  patching Windows, which Beacon never does. On Windows Server with Remote Desktop licences, Beacon attaches to each
  session the owner approves ([ADR 0051](decisions/0051-independent-sessions-native-versus-gateway.md)). On Linux
  (ADR 0066), a separate desktop per user is ordinary and comes with the Linux host.
- **Reattach:** a connection that drops leaves the desktop as it was and Connect returns to it; that already holds for
  the console and gets a test.

### Input fidelity

Now: keyboard by key codes and text, IME composition, mouse and wheel, touch on the phone. Missing: keyboard layouts
sent by physical key (so AltGr and dead keys behave as on the remote layout), every shortcut (the browser keeps
Alt+Tab, the Windows key and Ctrl+W), relative mouse for games and 3D, pen with pressure, multi-touch, a
high-resolution wheel. Plan: send the physical key (`KeyboardEvent.code` to scan code) with a text fallback; the
Keyboard Lock API in full screen for the system shortcuts; Pointer Lock with raw movement for relative mouse; pen and
touch through Windows' synthetic pointer injection (`InjectSyntheticPointerInput`, no driver); wheel in fractions of a
notch. Tested with the [input matrix](input-acceptance-matrix.md). Better than: VNC (no IME, no pen) and RDP web
(no shortcuts in a browser).

### Text quality

Now: H.264 at the screen's own size; colour edges of small text are slightly soft (4:2:0). Plan: a lossless refresh of
still regions after the screen settles, and later H.265 or AV1 with 4:4:4 where the encoder has it (the native viewer
first). Better than: VNC, which is lossless but slow; Beacon keeps video speed while moving and full sharpness at rest.

### Platforms, enterprise, trust

macOS and Linux hosts, an iPhone/iPad viewer and a native viewer; teams, roles, single sign-on and audit export
([ADR 0065](decisions/0065-organization-roles-policy-and-audit.md)); a publicly trusted signing certificate,
automatic updates and an independent security review. These are the later stages in the roadmap.

## Needs the owner

- A relay service or relay regions for the internet path (Cloudflare TURN or own regions): a cost.
- Driver signing (EV certificate and Partner Center) for microphone, USB, smart card and serial: a cost and an
  identity check only the owner can do.
- A Windows Server computer with Remote Desktop licences, if several simultaneous desktops on one Windows computer are
  wanted.
