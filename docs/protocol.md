# Protocol

The messages between the website, the server and the devices. The exact shapes are in `packages/protocol/src`, which refuses
unknown fields. Every app is released together, so there is one current version of each message.

## Signed messages from a device

Each device has an Ed25519 key. A signed message is UTF-8 text with one value per line and no newline at the end. The first line
names its purpose, so a signature for one purpose never works for another:

```text
beacon-remote:heartbeat:v3
<device id>
<Unix time in milliseconds>
<random nonce>
…the message's own fields
```

The server refuses a time more than 30 seconds away and any nonce it has seen. Keys and signatures travel as standard base64.
Purposes include presence, access settings, support, chat, alerts, push, viewers and removal; the lock screen has its own
([sign-in service](signin-authority.md)). A device counts as online for 45 seconds after its last signed presence.

## Adding a device

The device shows a code and a link; the signed-in person approves it, or enters a code made on the website
([0074](decisions/0074-setup-in-one-go.md), [0088](decisions/0088-one-address-for-a-new-device.md)). A code works once, for five
minutes ([0050](decisions/0050-readable-device-pairing.md), [0070](decisions/0070-shorter-plain-pairing-codes.md)).

## A session

1. `POST /api/machines/:id/sessions` asks to view or control. The computer gets it in the answer to its signed presence, with a
   token bound to session, computer, scope and end. The database keeps only the token's hash; no token is in an address.
2. Both sides open `/api/sessions/:id/signal`: the computer with its token, the viewer with its cookie and the exact origin.
   Unattended Windows computers use the sign-in route instead.
3. The computer offers, the browser answers. The server passes on only bounded offers, answers, candidates and permission
   messages, never picture or input.
4. The computer asks every second for its authorization to go on; the answer is valid for three seconds, counted from its own
   request. Without it, capture stops and held keys are released.
5. Either side may reconnect within a limited time ([0086](decisions/0086-a-session-survives-an-app-restart.md)). Stop, sign-out,
   a removed device or a lowered permission ends the session for good.

Picture, sound and tools travel over WebRTC. Each tool has its own data channel and its own permission, and the device checks it.
Input carries a rising number and is refused when old, too fast or without control.

## The relay

A session gets short-lived relay credentials that end with it ([0007](decisions/0007-session-scoped-relay-credentials.md)). They
let someone use the relay, never a device. Only UDP relaying is supported.
