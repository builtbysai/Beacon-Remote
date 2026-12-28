# 0088: One address adds any device

Status: accepted December 28, 2026, at the owner's request ("the address should include a connection code … show the QR as
needed and also show the place to input the code always"). Changes 0050 and 0070 where they give the code five minutes.

## What changed

- **Add a device shows one address with the code in it:** `remote.builtbysai.com/add#AB3K-9PQ2`. Opened on the new device, it
  offers the right app and then hands the code to it. There is no choice between Windows and Android to make first.
- **The QR code, shown when asked for, is that same address.** Any phone's camera opens it, with or without the app.
- **The field for a code the device shows is always there**, below the address.
- **Both apps read the address** when it is scanned, pasted or typed, with or without `https://`.
- **A code lasts 15 minutes instead of five.** It now has to survive a download and an installation.

## What stays

- The code is in the fragment, which browsers do not send, so it is in no server or proxy log.
- An address alone adds nothing. The app names a server that is not the usual one and waits for the person's Continue or
  Pair. The page says whose account it is about: the one that made the code.
- Codes are hashed in the database, work once, and the ten-per-account and ten-tries-a-minute limits are unchanged. Three
  times the life means three times the guesses of 0070's calculation: about 150 in a trillion for one address, and for its
  thousand addresses against ten thousand active codes about one in seven hundred per 15 minutes. That size is far off, and
  0070's per-code limit is still the next step before it.
