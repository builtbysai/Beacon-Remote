# Remaining device tests

The short list of what still needs a real device, the lab laptop or the owner, and where results go. The open items
and what passing looks like are in the [roadmap](roadmap.md)'s testing queue; this page says how to run them and keeps
the most recent results. Earlier results (every run up to November 30, 2026) are in the
[testing ledger](history/testing-ledger-2026-11-30.md).

## How to run

- **Lab laptop (Windows):** `scripts/lab/` — keep the tunnel up (`node scripts/lab/tunnel.mjs keep`), start the test
  server (`lab-development.ts`), then `node scripts/lab/e2e.mjs` with the flag for the check: `--latency`,
  `--timeline`, `--sharpness`, `--monitors`, `--wait-end`. The script types the BeaconTest password only when Windows
  shows BeaconTest's own prompt; never type the owner's PIN or password.
- **Pixel (Android):** install the debug or release build, pair to the lab test server through `adb reverse`, and use
  the phone; record the build, Android version and network.
- **Owner checks:** anything judged by eye or ear, any physical power or cable change, and anything on the owner's own
  account.

## Recording a result

Add a dated line under "Latest results" (newest first): what ran, the build, the device and network, the numbers, and
pass or fail. Then move the item from the roadmap's testing queue into its "Where it stands" table. A green build or a
health check is never a result here.

## Latest results

- **December 23, 2026 (`main` `428062f` plus the unused broker module, no lab device; emulated, does not close a device
  item):**
  - **This PC to itself** (`this-pc.mjs`, i5-1145G7, attended path, 1080p60, loopback, 1 ms round trip): keystroke to
    picture 55 ms median, p90 67 ms, best 38 ms, 60 of 60 keys; frame arrival 41 ms; Connect to picture 2.3 s. With an
    emulator running on the same processor: 122 ms median, p90 284 ms (720p).
  - **Android 16 emulator, debug build:** app replaced while available: back in 6.3 s without opening it; network off
    12 s and on: back in 3.8 s; Wi-Fi off with mobile data left: 14.7 s; Wi-Fi on: 5.0 s. Unattended connect 3.5–3.9 s
    to a picture at 2 fps; a click from the viewer opened a page on the phone.
  - **Found:** a viewer that vanishes (browser crash) keeps a trusted session's one controller place for up to five
    minutes (`RECONNECT_TRUSTED_MS`). A new viewer gets "Could not start video. Check that your computer is online and
    no session is active", with no way to take over.
  - **Found:** `uiautomator dump` unbinds Beacon's accessibility service while it runs. The Pixel note "the lab app's
    accessibility check blocks control" may have the same cause; check it on the phone without it.

- **December 1, 2026 (`4144c65`, lab laptop, unlocked Connect, `--fast-target`):** keystroke to picture 127 ms median,
  p90 202 ms, best 104 ms (round trip 45 ms); computer's part 32 ms (press to captured 18, captured to encoded 6 with
  the graphics-card conversion, encoded to sent 7); colours checked on a viewer screenshot; lock to desktop passed
  (password to desktop 1.0 s).

- **December 1, 2026 (`de639b1`, lab laptop, unlocked Connect, `--fast-target`):** keystroke to picture 143 ms median,
  p90 285 ms, best 92 ms (round trip 40–120 ms); computer's part 45 ms (press to captured 19, captured to encoded 18,
  encoded to sent 6).

- **December 1, 2026 (branch `perf/latency-path`, lab laptop, lab internet path, 40–60 ms round trip):** keystroke to
  picture 229 ms median, p90 340 ms with the direct video path, against 304/670 ms on the ordinary track in the same
  session; 1353 of 1359 frames decoded and shown. Computer's part: press to captured 18–26 ms, captured to encoded
  24–26 ms, encoded to sent 6 ms. Lock to desktop passed (password to desktop 1.0 s); after a restart the sign-in
  screen was reachable and BeaconTest signed in through the viewer (password to desktop 1.5 s).

- **November 30, 2026 (build `9261047`, lab laptop, lab internet path):** keystroke to picture 270 ms median (p90
  402 ms); unlocked Connect to picture 3.1–3.2 s; locked Connect 4.7–5.2 s; password to desktop 0.6–1.0 s; three
  monitors one at a time and all at once; Switch user ends with "Someone else signed in" and never shows the other
  account (owner-checked); still-screen sharpness flat over 8 s at native size.
