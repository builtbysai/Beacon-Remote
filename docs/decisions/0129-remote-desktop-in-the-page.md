# 0129: Remote Desktop to another computer, in the page

Status: accepted January 1, 2027. G6 in the [roadmap](../roadmap.md). Amends 0114, which left RDP out.

## Context

Remote Desktop begins with TLS and, on Windows today, Network Level Authentication (CredSSP) over it. A page cannot open a TCP
connection or do that TLS itself, so the encryption has to end on the computer ([0114](0114-vnc-in-the-page.md)). The owner's
conditions: Network Level Authentication, the other computer's identity checked, no saved password, no open port.

## Decision

- More, The computer, "Remote Desktop" shows the desktop of another computer in the connected computer's network. It works like VNC
  there ([0114](0114-vnc-in-the-page.md)): the lane of the tunnels ([0082](0082-a-tunnel-to-a-port.md)) and its rules, the owner's own
  connection only, the computer unlocked, nothing logged but that a tunnel was open. No port is opened to the internet.
- **IronRDP's web client** (MIT or Apache 2.0, maintained by Devolutions) speaks Remote Desktop in the page, unchanged. It is loaded the
  first time Remote Desktop is opened. Its license is in `/licenses.txt`. The site's rules allow it to run WebAssembly
  (`'wasm-unsafe-eval'`) and to read its own code from a `data:` address; no other script from text is allowed.
- **The computer does the TLS, as "RDCleanPath" describes.** The page opens the connection with `OPEN_RDP` and sends its first Remote
  Desktop message with the computer it means. The computer checks that it is the one this connection was opened for, passes the message
  on, reads the answer, refuses one that does not choose TLS or Network Level Authentication, does the TLS handshake and answers with
  the other computer's reply and certificates. From then on the page's bytes go through that TLS connection.
- **The owner checks the other computer.** Its certificate's SHA-256 is shown before anything of the sign-in leaves the page. The page
  goes on only when the owner says it is the right computer, and remembers that in this browser for this computer and address. A
  different certificate is asked about again, with a warning.
- **Network Level Authentication.** The owner types the user name and password each time. The password goes to the client once and is
  then forgotten; it is encrypted for the other computer's key, and the connected computer sees only TLS. Nothing is kept. The old
  Remote Desktop security without TLS is never offered.

## Limits

- The desktop only: no clipboard, sound, files or printers yet.
- A computer with Windows Home cannot be reached: it has no Remote Desktop to offer.
- A virtual machine's host (Hyper-V) is not served.
