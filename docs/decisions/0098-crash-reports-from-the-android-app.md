# 0098: Crash reports from the Android app

Status: accepted December 28, 2026. The owner asked for Firebase Crashlytics on Android only: opt-in, cleaned, free.

## Decision

- **Off until the person switches it on,** under Privacy in the app. While off, Google's crash code is passed over: a
  crash is not even kept on the phone, so nothing from before a yes can be sent after it.
- **The error's own words never reach Google's code.** They can name a file, an address or a device. Every error is
  replaced by one with the same kind, causes and places in the code. Android's own log on the phone keeps the original.
- **Also a few errors the app survived:** capture that did not start, a screen picture, a file step or a server message it
  could not handle.
- **Nothing else.** No user id, log lines or custom values, no Analytics, and no message that the app was opened (Google's
  library sends one by default; `firebase_sessions_enabled` is off).
- **No Google build plugin.** The app's code is not renamed, so reports are readable as they are.

## The version stays at 20.0.6

From 21.1.0 (November 2026) Google's library uploads a copy of the app's memory when that runs out on Android 17 and
later. Such a copy can hold the shared screen and the phone's key. Google documents no switch for it. 20.0.6 is the last version
without that code or its preparation. A unit test reads the library and fails if it comes back.

## What Google receives

The kind of error, places in the code, phone model, Android and app version, free memory and storage, battery level,
orientation, and an installation number. Google keeps it for 90 days. The privacy policy says so.

## Cost

None: Google lists Crashlytics for mobile apps as free on every plan. Export to BigQuery, which can cost, is not used.

## Tested

On the Android 16 emulator with the owner's Firebase project and crashes made on purpose (`CrashTest`, debug builds only):
off, nothing is kept or sent, even after switching on later; on, the crash waits while offline and leaves once online; a
stored report was read and held none of the error's words. Not tested: a real phone. Crashes inside the video library's
native code are not reported.

A report already waiting to be sent when the person switches off is still sent.

## Going back

Remove the switch, `CrashReports.start` and the dependency. Reports already sent go after 90 days.
