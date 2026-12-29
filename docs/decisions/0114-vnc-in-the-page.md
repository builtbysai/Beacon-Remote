# 0114: VNC to another device, in the page

Status: accepted. The owner ordered it on December 29, 2026 (free items only).

## Decision

- More, The computer, "VNC" shows the screen of another device in the computer's network: a server, a Raspberry Pi, a KVM device. It works
  on a phone, because nothing has to be installed on this side.
- The connection runs through the lane of the tunnels ([0082](0082-a-tunnel-to-a-port.md)) and keeps its rules: the owner's own unattended
  connection only, the computer unlocked, nothing logged but that a tunnel was open. It ends in the page and not in the app.
- noVNC (MPL 2.0) speaks VNC, unchanged. The page loads it when VNC is opened. Its source and the licenses of all libraries in the site
  are named in `/licenses.txt`.
- The password is asked for each time, goes to noVNC and is not kept. The last five devices are kept in this browser: address and port.
- A device with a key of its own (RSA-AES) shows it, and the person says whether it is the right one.

## Limits

- Many VNC servers do not encrypt. Then the way from the computer to the device in its network is open, as with every VNC program. The way from
  the page to the computer is always encrypted.
- No clipboard, sound or files.

## RDP

Not built. A page cannot do the encryption that Windows' Remote Desktop starts with, so it would have to end on the computer, with
a part of its own there. Remote Desktop to another computer already works: on the connected computer's desktop, or through a tunnel.
