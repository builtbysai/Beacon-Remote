# 0071: A latency budget, and the path to it

Status: proposed December 1, 2026, after the owner set the bar: keystroke to picture should be about 25 ms, and anything
more than 50 ms is unacceptable. This record says what is physically possible, where today's time goes, and the
order of work. Each step lands behind a setting, is measured on the lab laptop with `e2e.mjs --latency`, and becomes
the default only when it is no worse on every other measure.

## What is possible

Keystroke to picture is one full network round trip (the key travels to the computer, the picture travels back) plus
the work at both ends. No server, relay or edge network removes the round trip: London to New York is about 70 ms there
and back in fibre before any work is done. So the targets are:

| Where the viewer is                  | Target                     | Unacceptable above         |
| ------------------------------------ | -------------------------- | -------------------------- |
| Same network as the computer         | 25 ms                      | 50 ms                      |
| Over the internet, direct path       | network round trip + 20 ms | network round trip + 50 ms |
| Over the internet, through the relay | relay round trip + 20 ms   | relay round trip + 50 ms   |

Every run reports the network round trip next to the result, so our own time and the network's are never confused.

## Where the 270 ms goes today (lab, November 30)

- **The computer's own part, ~36 ms:** capture is polled (`AcquireNextFrame(0)` on a 10 ms tick, a 16 ms minimum
  interval), input is read on a 10 ms tick, then colour conversion, hardware encoding and packetising.
- **The browser's jitter buffer, ~55 ms:** Chrome holds video frames to smooth arrival times. The page already asks
  for zero (`jitterBufferTarget`, `playoutDelayHint`), and Chrome ignores it below its own estimate.
- **Decode and display, ~15–25 ms:** the decoder, then waiting for the next screen refresh.
- **The network, the rest (~150 ms):** the lab browser offers only its default-route addresses, so it can't use the
  direct cable to the laptop, and the connection takes the long way round. If that is through the relay on the Oracle
  server in Ashburn, every packet crosses the Atlantic twice in each direction.

## Decision: the order of work

1. **Measure the path on every run.** `e2e.mjs --latency` and the session quality record report the candidate pair
   (host, reflexive or relay), its round trip and the relay's location. This is first: it says how much of the target
   is reachable at all from a given place.
2. **Direct path first, relay last.** Offer every usable local address (not only the default route), IPv6, and ask
   the router for a port mapping (UPnP/NAT-PMP/PCP, only on the owner's own network, off by a setting). Same network
   then means a LAN round trip of under 2 ms.
3. **A relay near both ends when it can't be direct.** One relay in Ashburn is wrong for a viewer and computer that
   are both in Europe. Options, in the order to evaluate: Cloudflare's TURN service (anycast, nearest edge to each
   end; it is a paid service beyond its free allowance, so it needs the owner's decision and account), or our own
   relays in the regions the owner uses. Cloudflare Workers are not part of this: they run web requests, not media,
   and would only speed up connection setup.
4. **Cut the computer's own part to under 10 ms.** Wait on the frame instead of polling (a blocking
   `AcquireNextFrame` with a short timeout on a dedicated thread), read input as it arrives instead of on a tick, encode
   with the encoder's lowest-latency settings (no lookahead, one slice per frame row band, intra refresh instead of
   periodic keyframes so no frame is ever much larger than the others), and send each frame's packets paced over
   2–3 ms instead of one burst.
5. **Bypass the browser's jitter buffer: a direct video path in the browser.** Send the encoded frames on an
   unordered, no-retransmit data channel of the same peer connection and decode them with WebCodecs
   (`optimizeForLatency`), drawing each frame the moment it is decoded. This removes the ~55 ms buffer while staying in
   the browser. Loss is handled by intra refresh and the existing keyframe-on-request; congestion by the data
   channel's own control plus the encoder's bitrate following the measured rate. The ordinary WebRTC video track stays
   as the fallback for browsers without WebCodecs and for lossy links where it does better.
6. **Display without waiting.** Draw on a low-latency canvas (`desynchronized`), and run the desktop at the viewer's
   refresh rate (120 Hz when the viewer's screen has it).
7. **A native viewer for Windows and macOS.** Hardware decode straight to the screen, no browser buffers, every
   shortcut. This is the end state for the 25 ms target on a LAN; steps 4–6 bring the browser within a few ms of it.

## Budget after the work (same network)

Input to the computer ~1 ms, waiting for the next frame ~4 ms at 120 Hz, capture and conversion ~2 ms, encode ~4 ms,
network ~1 ms, decode ~3 ms, display ~4–8 ms: about 20–25 ms.

## What would make this wrong

If the direct video path loses more pictures than the WebRTC track on ordinary home Wi-Fi, it stays an option for good
networks only. If a browser blocks low-latency drawing, the native viewer becomes the only route to 25 ms there.

## Needs the owner

A relay service or regions (step 3) costs money; nothing is ordered until the owner picks one. Everything else is
code.
