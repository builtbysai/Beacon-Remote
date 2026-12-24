# 0073: The viewer's camera as a camera on the computer (roadmap M6)

Status: accepted December 23, 2026. Built so far: the browser's camera, encoder and Camera button, the
`beacon-camera-v1` lane, putting frames together and decoding them on the computer, and the line in the notice. The
virtual camera and its DLL (`apps/windows-camera`) are written and tested inside one program, never yet by Windows'
camera service. The one-time elevated setup registers it (`camera_setup.rs`). Still to do: the Windows 11 run. Until a computer has the DLL registered it does not offer the camera, so nobody sees the button. H.264 Baseline only; the VP8 fallback is left out until a browser needs it. The owner approved device redirection in the parity plan
("Webcam ... Build first", [rdp-vnc-parity-roadmap.md](../rdp-vnc-parity-roadmap.md)); this record says how, so the
build can start from an agreed design. Points marked **verify** must be confirmed on Windows 11 before code depends
on them.

## What it is

RDP's camera redirection, the Beacon way: while the owner is connected, the camera on the viewer's device appears on
the computer as an ordinary camera named "Beacon Remote camera", which Teams, Zoom, the Camera app or a browser can
choose. It shows only while the person at the viewer has turned it on, and goes when they turn it off, Stop, or the
connection ends.

## Decision

1. **Computer side: a Windows 11 virtual camera, no driver.** The owner's session program calls
   `MFCreateVirtualCamera` (Windows 11, build 22000 or later) with a software camera source, **session lifetime**
   (removed when our program releases it or exits) and **current-user access** (only the signed-in owner's programs
   see it), then `Start`. Windows 10 does not offer it: the viewer does not offer the camera to a computer that does
   not advertise it.
2. **The frame source runs in Windows' camera service.** A virtual camera's frames come from a COM media source
   (`IMFMediaSource`/`IMFMediaSourceEx` with one video stream) that Windows loads into its Camera Frame Server
   service, not into our program. So:
   - the installer ships and registers one small DLL, `beacon_camera_source.dll`, under its own CLSID, machine-wide
     (**verify** that a per-user registration is not visible to Frame Server, as we expect, since it runs as another
     account);
   - the DLL travels **inside the signed agent program**, not beside it: the elevated setup writes it to
     `Program Files\Beacon Remote Camera\<hash>` (administrators only) and registers it from there, so no file in the
     user's own folders decides what a Windows service loads. Repair replaces it, removing the last sign-in installation
     takes it away, and a copy the service still has open goes at the next restart. A failure here never fails setup;
   - the session program hands it decoded frames through **shared memory** (three NV12 pictures of 1280×720, smaller
     ones fitted in with black beside them). _Changed December 23:_ the DLL creates that memory, not the session
     program. The service runs as `LocalService` in session 0, so the memory must be machine-wide (`Global\`), and an
     ordinary user has no right to create that (`SeCreateGlobalPrivilege`). Its access list lets in SYSTEM,
     LocalService and the one owner, whose identifier the session program gives the camera as an attribute. The memory
     exists only while a program uses the camera, so otherwise nothing is copied;
   - the DLL does nothing but copy frames out of the ring into Media Foundation samples. It parses nothing from the
     network, opens no other file or key, and when there is no fresh frame it repeats the last one, then a black
     frame after 2 s.
   - the DLL and the session program check everything the other wrote: slot numbers, and that a picture did not change
     while it was copied. Windows' two functions are looked up at run time, because Windows 10 lacks them and linking
     to them would keep the session program from starting there.
3. **Viewer side: the browser's camera, encoded once.** "Camera" in the viewer asks `getUserMedia({video})` (the
   browser's own permission prompt is a second consent the computer cannot get around), encodes with WebCodecs
   `VideoEncoder` as H.264 Baseline (VP8 if H.264 encoding is not offered), 640×480 or 1280×720 at up to 30 fps,
   about 1.5 Mbit/s, a keyframe every 2 s and on request.
4. **On the wire: a new lane, `beacon-camera-v1`,** opened by the worker only after the viewer asks (`camera` attention
   input, advertised as `camera` in the display message), unordered with no retransmits like sound (`beacon-sound-v1`):
   a late frame is useless, and a lost one is repaired by the next keyframe, which the computer asks for after a gap.
   Frames from viewer to computer: a small header (frame number, keyframe flag, width, height, timestamp) and the
   encoded bytes, split to fit the 256 KiB message limit.
5. **Decoding on the computer.** The session program decodes with Media Foundation's H.264 (or VP8) decoder
   transform, hardware when available, and checks width, height and frame size against the limits above before
   anything is decoded; anything else drops the frame and asks for a keyframe. The decoder runs in the session
   program, never in the camera service.
6. **Permission and visibility.** The camera is its own permission (AGENTS.md: every capability beyond viewing and
   control sits behind its own explicit, revocable permission): never on by default, never part of the owner's
   one-time tool setup, turned on per connection by the person at the viewer. While it is on, the sharing banner on
   the computer says "Your viewer's camera is on" with Stop, and the viewer shows a lit Camera button. Off, Stop,
   pause, a lease that is not renewed or the connection ending stops the browser's camera, closes the lane and
   releases the virtual camera at once.

The owner's session program says whether it can show a camera (`{"type":"camera","available":…}` on the relay's
control lane); the worker adds `camera` to the display message only then, and opens the lane only when the viewer
asks. The website must be deployed before an installer that offers the camera, because an older viewer refuses a
display message with a field it does not know.

## Why this way

- `MFCreateVirtualCamera` is the only built-in way to add a camera that every program sees without a kernel or AVStream
  driver, so it needs neither driver signing nor the owner's Partner Center decision (which the microphone, USB, smart
  cards and serial still wait for).
- Session lifetime and current-user access mean nothing stays behind if the session program crashes, and other users
  of the same computer never see the camera.
- Decoding in our own program keeps the code that runs inside a Windows service tiny and free of untrusted input.
- Encoding once in the browser keeps the viewer's upload at about 1.5 Mbit/s; raw frames would not fit a home upload.

## Costs and limits

- Windows 11 only. Windows 10 computers do not get the camera.
- The installer registers a COM class machine-wide, a new kind of change for it: uninstall must unregister it, and the
  DLL must be signed with the same certificate as the rest of the install.
- Our code runs inside a Windows service. It must be reviewed with the SYSTEM worker (later stage 1, independent
  security review), and kept to the copying described above.
- No sound: the camera carries no microphone. The viewer's microphone still needs a signed audio driver (owner
  decision, "Needs the owner").
- A program that already opened the camera sees black frames, not an error, when the viewer turns the camera off.
  That is what a physical camera with a privacy shutter does, and it keeps Teams and Zoom from crashing.

## Not decided

- Whether the owner's trusted connections may keep the camera on across reconnects (start with: off on every new
  connection).
- Several cameras on the viewer (start with the browser's default, with a picker later).
- The Android host and the future macOS and Linux hosts (each needs its own mechanism).

## Tests needed before it counts

Unit: the lane's frame header and size limits on both sides, the keyframe request after a gap, the shared-memory ring
(writer and reader, a stale writer, a torn frame never shown), and the camera released on every end path (Stop,
pause, lease expiry, connection end, session program exit).
Lab (Windows 11 lab laptop, Chrome): turn Camera on and see "Beacon Remote camera" in the Camera app and in a
browser's camera picker, moving with under half a second of delay; turn it off and see black frames, then the camera
gone after Stop; a Windows 10 computer offers no Camera button; a second Windows user signed in on the same computer
never sees the camera.
