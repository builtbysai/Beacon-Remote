# 0071: A latency budget, and the path to it

Status: accepted December 1, 2026 (steps 1 and 5 built, step 4 started), after the owner set the bar: keystroke to picture should be about 25 ms, and anything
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

## Where the time goes (lab, measured December 1)

The November 30 guess blamed the network; the per-step trace (e2e.mjs --latency and the laptop's
`latency:` log lines) showed otherwise. The lab path is direct (server-reflexive to server-reflexive through the
router) with a **37–106 ms** round trip, so most of the time was ours:

| Step                                                     | Before       | Now (Dec 1)                    |
| -------------------------------------------------------- | ------------ | ------------------------------ |
| Key press reaching Windows to the changed frame captured | 18–26 ms     | same                           |
| Captured to encoded (colour conversion, then encode)     | 31 ms        | 24–26 ms (conversion threaded) |
| Encoded to sent                                          | 6 ms         | same                           |
| Browser jitter buffer                                    | 80–280 ms    | bypassed by the direct path    |
| Keystroke to picture, median (p90)                       | 304 (670) ms | **229 (340) ms**, best 155 ms  |

Most of the ~100 ms that looked unexplained was Notepad: Windows 11 Notepad takes tens of milliseconds to redraw after a
key. Against a window that repaints within one frame (`e2e.mjs --fast-target`, `scripts/lab/latency-target.ps1`)
keystroke to picture is **143 ms median, best 92 ms** on the same path: the network round trip (40–120 ms on the lab's
internet path) plus the computer's 45 ms (19 ms waiting for capture, 18 ms conversion and encode, 6 ms to send) plus
the viewer's decode and display. Comparisons with RDP or VNC must use the same target window.

Since then (December 1, same path, `--fast-target`): capture waits for Windows' next frame instead of polling, the
owner's desktop is converted to NV12 on the graphics card (D3D11 video processor, BT.601 studio range; only NV12 is
read back), and the send loop serves a finished frame before its housekeeping. The computer's part went from 45 to
**34 ms** (press to captured 18, captured to encoded **6–10** from 19, encoded to sent **4** from 7); keystroke to
picture **127–128 ms median**, p90 202–221 ms, with a 45–49 ms round trip. In the viewer the direct path takes 1 ms to
decode and 6 ms to put the frame on screen, so about 35–40 ms remain between the keystroke and the frame reaching the
page beyond the round trip and the computer's part. The WebRTC library adds no pacer (NACK, receive-side TWCC and
reports only). Next: an input ping on the sign-in connection to measure the input's own one-way time, then the
same-network measurement (Chrome hides its local addresses behind mDNS names, so the lab's cable is not used yet).

Built December 24, measured on the development computer only (Intel Iris Xe, 60 Hz; not yet in the lab):

- **Keyframes only when asked.** A still Full HD page of text sent a 192 KB keyframe every second against about 400
  bytes for a small change (682 KB at 4K). The sign-in connection sends one when the viewer asks, so periodic ones now
  come once a minute. The older desktop path cannot be asked and keeps one a second. This Intel encoder honours the
  setting only before it starts. Its speed setting gained nothing (fastest) or cost 5 ms (best), so it stays at the default; encoding
  takes 8–9 ms at Full HD and 23 ms at 4K, part of it copying the picture back from and to the graphics card.
- **No pause after a lone frame.** The loop slept out the interval after every frame, up to 16 ms if a key was pressed
  just after a caret blink. It now paces the average rate.
- **The viewer's hidden local address.** A browser sends a random `.local` name instead of its address. The WebRTC stack
  asks for it on a socket of its own, without a firewall rule and on one adapter; the worker now also asks Windows, so it
  can send to the viewer first and its firewall lets the direct path through. Whether this was what kept the lab on the
  internet path is for the lab to show.

Next here: keep the picture on the graphics card from capture to encoder (no copy back and forth), which matters most
at 4K. IPv6 waits for an IPv6 STUN address: a browser hides its IPv6 address too, so offering ours alone opens nothing.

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
   Also (December 24): who is signed in on the console and whether it is locked is asked of Windows at most every
   10 ms, not before every message and frame. Only a "yes" is reused. The lease, a stop, the active console session,
   the account allowed and this thread being on the desktop that receives input are still checked on every call, so a
   lock, a UAC prompt or a user switch is seen at once; anything that does not match asks Windows again.
5. **Bypass the browser's jitter buffer: a direct video path in the browser (built December 1).** The picture still
   arrives as ordinary RTP video (its retransmission and congestion control stay), but the page takes each complete
   encoded frame from the receiver with Chrome's encoded streams, before the jitter buffer, decodes it with WebCodecs
   (`optimizeForLatency`) and shows it through a generated track on the same video element. Frames are also passed
   on unchanged, so the browser's own decoder keeps the ordinary track ready as the fallback and keeps asking for
   keyframes after a loss. A first version sent the frames on an unordered data channel instead; over the WebRTC
   library's SCTP it carried about 400 kbit/s and lost whole keyframes, so it was dropped. Chrome and Edge only;
   other browsers keep the ordinary track, and `localStorage` `beacon-direct-video` = `off` turns it off.
6. **Display without waiting.** Draw on a low-latency canvas (`desynchronized`), and run the desktop at the viewer's
   refresh rate (120 Hz when the viewer's screen has it).
7. **A native viewer for Windows and macOS.** Hardware decode straight to the screen, no browser buffers, every
   shortcut. This is the end state for the 25 ms target on a LAN; steps 4–6 bring the browser within a few ms of it.

## Budget after the work (same network)

Input to the computer ~1 ms, waiting for the next frame ~4 ms at 120 Hz, capture and conversion ~2 ms, encode ~4 ms,
network ~1 ms, decode ~3 ms, display ~4–8 ms: about 20–25 ms.

## What would make this wrong

If the direct video path shows more broken pictures than the ordinary track on a lossy link, it gets a quality check that
falls back on its own. If a browser blocks low-latency drawing, the native viewer becomes the only route to 25 ms there.

## Needs the owner

A relay service or regions (step 3) costs money; nothing is ordered until the owner picks one. Everything else is
code.
