# Architecture

The code and the [decision records](decisions) win where this page differs.

## Parts

- **Windows app** (Rust, installed per user): the host window (every question and setting, tray), the agent (identity,
  presence, sessions) and the session helper (capture, H.264, input, files, clipboard, sound, printing, terminal).
- **Windows services**, only with unattended access: one reports the computer online before sign-in and can do nothing else;
  the sign-in service runs a worker in the console session that shows the lock screen, administrator prompts and the
  owner's desktop ([sign-in service](signin-authority.md)).
- **Installer**: one signed program (self-signed certificate). It also runs temporary support without installing.
- **Website** (React, Vite): account, devices and the viewer. **Backend** (Fastify, PostgreSQL): accounts, pairing,
  permissions and signaling. **Relay** (Coturn), Remote's own. **Android app** (Kotlin): a phone that can be viewed and
  controlled.
- `packages/protocol` holds the shared messages, `crates/remote-core` the shared Rust rules.

```text
Browser ── HTTPS and WebSocket: who may do what ── Backend + PostgreSQL
   │                                                     │
   └── WebRTC: video, sound, data channels ── Windows helper, sign-in worker or phone
              directly if possible, else through the relay
```

## A connection

1. The backend checks the account and the computer's policy and issues a short lease. Several people may watch; one drives.
2. Offer and answer pass through the backend. The computer signs its WebRTC fingerprint through a chain that starts at its
   own key; the browser remembers that key and refuses an unattended computer that cannot prove itself
   ([0061](decisions/0061-peer-authentication-above-signaling.md)). An unattended computer also accepts only browsers on its own
   list ([0078](decisions/0078-approve-each-browser.md)).
3. WebRTC connects directly if it can, else through the relay, which carries only encrypted packets.
4. In Chrome and Edge the page decodes H.264 itself and skips the jitter buffer
   ([0071](decisions/0071-latency-budget-and-direct-video.md)). Input, clipboard, files, camera, printing, terminal and tunnels
   are data channels.
5. The lease is renewed every second. When it lapses, or on Stop, capture ends and held keys are released on the computer
   itself, also without a network. A reconnect gets a new check; it never revives an ended session.

## Capture and encoding

An attended session uses Windows Graphics Capture with Windows' own border, and stops on the secure desktop. The sign-in worker
uses DXGI Desktop Duplication. Windows Media Foundation encodes, on the graphics card if that works
([hardware encoding](hardware-encoding.md)). Pixels stay in memory.

## Accounts and trust

A passkey, Google or an emailed link; a password of at least 8 characters is the fallback
([0075](decisions/0075-ways-to-sign-in.md)). A device is added by one address with a code
([0088](decisions/0088-one-address-for-a-new-device.md)). Each device keeps its own Ed25519 key and signs its presence.
Unattended access is off until the owner turns it on with one administrator approval ([guide](unattended-access.md)).

## Hosting

One Oracle server with Docker Compose, behind the Caddy that Beacon View owns. Remote has its own database, relay and
network. One backend process per database. See [deployment](deployment.md); for your own server, [self-hosting](self-hosting.md).

Remote and View stay independent: no shared accounts, cookies, database or relay, and camera access never gives access to a
desktop.

## Known limits

- For a person let in by hand, the computer relies on the server for who that person is.
- Windows warns at the first download, because the certificate is self-signed.
- Only UDP relaying is supported. A network that blocks UDP cannot be relayed.
