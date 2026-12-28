# 0091: Waking a phone with a push

Status: accepted December 28, 2026. Published on the owner's word so it can be tested on a real phone.

## Why

Android keeps the availability service connected in deep sleep (measured on an Android 16 emulator: presence never
stopped). Some phones end the app's process anyway to save battery. Such a phone was out of reach until its person
opened the app.

## Decision

- **Firebase Cloud Messaging, messaging only.** Google lists it as free of charge. The project
  has billing linked, which the owner accepted for this alone (crash reports followed later: [0098](0098-crash-reports-from-the-android-app.md)). No analytics, no Google
  build plugin, no start-up code: Google is contacted only once a phone is paired and available.
- **A push is a knock, not a message.** Its whole content is `v: 1`. It names no person, computer or session. The app
  starts its availability service, which asks the server with the phone's own signature, as it always did. A request is
  still answered on the consent screen; unattended access still follows the phone's own setting.
- **Sent when** a connection is requested, and by "Wake" on the website, now also offered for a phone that is not heard
  from. High priority, one waiting at a time, dropped after two minutes. If Google is
  busy or out of reach, three tries within a few seconds; requests at the same moment send one.
- **The address** is registered with a request signed by the phone's key, one per phone. It moves to the newest pairing,
  and is deleted by "Go offline", by removing the phone, and when Google reports it gone.
- **The person's stop wins.** "Go offline" cannot be undone from outside. Stopping the app in Android's list of active
  apps is respected too (Android 11 and later); Android reports some battery apps' kills the same way, and those are then
  not woken either. A force-stopped app receives no push at all.
- **If Android refuses the start** (it may lower a push's urgency), a notification says only "Tap to check for a request".

## Keys

`PUSH_KEY` on the server is the service account file in base64; the account may only send messages. The app's four public
values are read at build time from the private folder. Without either, everything works as before, without waking.

## Measured

Emulator, Android 16, app process killed, deep sleep forced: online again 4.3, 5.4 and 5.3 seconds after "Wake".
Not measured: a real phone, a phone maker's own battery manager, battery use, mobile data.

## Going back

Remove `PUSH_KEY` and restart: no push is sent and phones behave as before. The table can stay.
