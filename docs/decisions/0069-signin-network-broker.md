# 0069: A low-privilege network broker for the one connection (ADR 0068 stage 4)

Status: proposed November 30, 2026. Stage 4a (the wire) is built and unused. Stage 4b, slice 1 (December 23,
`broker_sandbox.rs`, unused): the broker starts in the AppContainer `BeaconRemote.NetworkBroker` with only
`internetClient` (since December 24 also `privateNetworkClientServer`, see below), in a kill-on-close job (one process, no child processes, no outside USER handles, clipboard or
system settings), on a desktop of its own unnamed window station, with an environment made for it; its pipe is
single-instance, ACL'd to it and checked by process id. A local test runs the real sandbox and measures what it
reaches: its pipe only (not the console's desktops or window station, the account's files, other pipes, or starting a
process). Found on the way: Windows grants every AppContainer the interactive `Default` desktop of `WinSta0`, so a
private desktop on `WinSta0` alone left the console's desktop open to the broker with every right but switching; a
window station of its own is required (rule 3). Slice 2
(December 24, builds with the `network-broker` feature only): the broker (`broker.rs`, the agent started as
`network-broker`), the worker's side (`broker_link.rs`) and the lane interface both paths share (`signin_lane.rs`). The
service starts the broker and hands its pipe to the worker, which gives it the lease with a signed proof, never the
key. Each lane has its own 1 MiB window in each direction and video its own of two frames, so an unread lane holds up
only itself; anything outside a window, an unopened lane or an unexpected frame ends the connection. Tested locally with
a real viewer peer and signaling socket (input, video, all lanes, reopening, permissions, Stop) and with a misbehaving
broker; the sandbox test also shows the internet reached and this computer's own loopback refused. First run as
SYSTEM on a real console on December 24 (lab VM, clean Windows 11, a direct connection over a network Windows calls
public): from the sign-in screen after a restart to the desktop on one connection, as fast as in process. That run
changed four things. The worker may not start processes, and keeps that limit: the service starts the broker, keeps its
job, moves the pipe into the worker and names the two handles once on their private channel; a worker built for the
broker never falls back to networking itself. SYSTEM's unnamed window station is the one its services share, so the
service names a new one. The container may read that station's security (`READ_CONTROL`), without which Windows ends it
while loading. It starts detached, because a hidden console would be a second process. Still open for 4b: the other
lab runs (unlocked Connect, files, UAC, another user, Stop and Disable); deriving the broker from a low-privilege service identity rather
than the worker's token; the review's word on `privateNetworkClientServer` (with
`internetClient` alone the broker cannot reach a viewer on the same network when Windows calls that network private, as
a home network usually is: no connection on the lab VM, and a normal one with the second capability. It also lets the
broker reach other devices on that network, and listen where the firewall allows it, which the in-process path can too);
and a server on loopback, as in the lab, needs Windows' loopback exemption for the container. It needs the owner's approval and, before it
ships, the security review that [0063](0063-system-session-attach-threat-model.md) and the roadmap already require for
the SYSTEM worker.

## Problem

Since [0068](0068-one-continuous-console-connection.md) the sign-in worker carries the whole session: the lock screen,
the password prompt, UAC and the owner's desktop. It runs with SYSTEM-derived authority because only that can capture
and inject on the secure (Winlogon) desktop. The same process also runs everything that faces the network: the
signaling WebSocket client, ICE, STUN and TURN, DTLS, SRTP, SCTP and the data channels, and the JSON on them. Those are
the parsers most exposed to hostile input. A memory-safety or logic bug in any of them would give a remote attacker
code running with the worker's authority, on the console.

Rust removes most memory-safety risk but not all (`unsafe` in dependencies, logic errors in a large protocol stack the
project did not write). The aim is that a full compromise of the network code yields no more than a connected viewer
already has.

## Decision

Split the worker into two processes for each connection.

- **Desktop worker (privileged, as today).** Capture (DXGI), the encoder, input injection, the Disable notice and
  banner, privacy mode, following the input desktop, the feature relay pipe to the owner's session program, and the
  connection's authority: the lease, its expiry ticks, revoke, Stop and Disable. It opens no socket.
- **Network broker (unprivileged, new).** The signaling WebSocket, the peer connection (ICE, DTLS, SRTP, SCTP), the
  video track and the data channels. It holds no Beacon key, cannot see or touch any desktop, and cannot extend the
  connection's authority.

The two talk over one private pipe per connection with a small framed protocol:

| Direction       | Messages (each bounded, strictly decoded, unknown kinds refused)                                                                                                                        |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Worker → broker | Start (lease id, instance, console, a short-lived signaling proof the worker signed), encoded video frames, data-channel messages to send (display, cursor, ended, feature lanes), Stop |
| Broker → worker | Peer connected / closed, data-channel messages received (input, attention, feature lanes), statistics (counts only)                                                                     |

### Rules that make the split worth it

1. **The broker cannot widen authority.** Every input and feature message it forwards is decoded and checked by the
   worker exactly as today (`SignInInput`, the relay's lanes, the scope's lease binding and sequence). The worker acts
   only while its own lease is live; the broker's word that a peer is connected opens the media gate only together with
   the worker's own authorization, as `connect_peer` does now.
2. **The broker never holds the worker's key.** The worker signs a single-use, short-lived signaling proof for this
   lease and hands it over; the server already binds signaling to the lease and instance.
3. **The broker runs with the least the network needs.** A restricted token derived from a low-privilege service
   identity, in an AppContainer (or at low integrity where AppContainer is unavailable) with only the client network
   capability, on its own window station and desktop, in a kill-on-close job owned by the worker. No access to
   WinSta0, the console's desktops, the pipe to the owner's session program, or the service's files.
4. **The pipe is private and one-to-one.** Created by the worker with an ACL for the broker's own identity and SYSTEM,
   first-instance only, the broker's process identity checked on connect, one connection per pipe.
5. **Fail closed.** A malformed frame, an oversized message, a broker that exits or stops answering, or a pipe error
   ends the connection exactly as a lost viewer does today: the scope stops, input is released on the original desktop,
   capture stops.
6. **Pixels stay on the privileged side.** Only encoded H.264 leaves the worker, which is what a viewer receives
   anyway. The broker never receives raw frames, the pointer's raw buffer or clipboard contents beyond what the viewer is
   sent.

## What a compromised broker can and cannot do

| Can                                                                     | Cannot                                                                                 |
| ----------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| See the encoded picture and the messages sent to the viewer             | Run code with SYSTEM or the console's authority, open the console's desktops           |
| Send input and feature messages, as the connected viewer could          | Send input outside a live lease, after Stop/Disable/revoke, or to another session      |
| Keep the connection busy until the lease expires (15 s without renewal) | Sign signaling or heartbeats, renew a lease on its own, reach the owner's session pipe |
| Drop or delay frames                                                    | Read the service's identity, files or other connections                                |

That is the same reach as a malicious viewer holding a valid lease, which the product already defends against with
visible sharing, Stop and Disable, short leases and server-side policy.

## Costs

- One extra process per connection (start-up adds tens of milliseconds; it can start while the worker waits for the
  lease, so Connect to picture should not grow).
- Each encoded frame crosses the pipe once (a copy of a few hundred kilobytes at most per frame).
- More code on the boundary, which is exactly what the review should read closely.

## Stages

1. **4a, the wire.** The framed pipe protocol as its own small module with strict decoding, size limits and fuzz-style
   tests (unknown kinds, truncation, oversize, out-of-order Start/Stop). No behaviour change.
2. **4b, the broker behind a flag.** The broker binary, the worker's side of the pipe, the token and job setup; the
   existing in-process path stays the default. Lab runs: lock → desktop, unlocked Connect, files, monitors, UAC,
   another user signing in, Stop and Disable, each with the broker.
3. **4c, the review.** The handle and token walk-through, refusal tests (wrong caller on the pipe, malformed frames,
   broker killed mid-session) and an external reviewer's sign-off recorded here.
4. **4d, default on.** The in-process network path is removed.

## Evidence required before 4d

- Tests that the broker cannot open the console's desktops, the owner's session pipe or the service's files.
- Tests that a frame the worker did not expect, at any point, ends the connection with input released.
- Lab latency and Connect to picture no worse than the in-process path (`e2e.mjs --latency --timeline`).
- The reviewer's sign-off.

## Not decided

Whether the broker is a second binary or a mode of the agent binary started with a different token (the review may
prefer a separate, smaller binary), and whether the desktop host's own connection (attended mode) moves to the same
broker later.

## Before it is turned on: signed offers (December 25, 2026)

Viewers now refuse an unattended offer that the worker has not signed (ADR 0061). The broker makes its own offers and has
no key for that, so its connections would all be refused. The worker must sign the broker's fingerprint, without handing
over its key, before the broker can be turned on.
