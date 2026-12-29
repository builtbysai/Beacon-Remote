# 0094: Alerts on a phone

Status: accepted December 28, 2026.

## Why

The bell on the website tells an owner what happened, but only once they open it; the emails cover the account's
safety and little else. The owner asked for alerts on their phone, with a choice of kinds and quiet hours.

## Decision

- **Chosen on the website, per phone, off at first.** "Alerts on this phone" in the phone's details: account security,
  devices added, offline or back, someone connects to a device. A phone lent to somebody else therefore learns nothing
  about the account by being paired, and cannot switch its own alerts on.
- **The push is a knock** (ADR 0091): it says `alerts` and nothing else. The phone fetches what waits with its own
  signature and says which ones it has shown; only those are done. A connected phone hears it with its presence instead.
- **The same list as the bell.** Alerts are the account notices of the last day that this phone has not shown. Nothing
  from before the choice is sent, and a phone is not told about itself.
- **Quiet hours** are whole hours in the owner's time zone. Only account security comes through; the rest waits, and
  shows afterwards even if a security alert was shown in between.
- **Urgency.** Account security wakes a phone from deep sleep. The rest may wait until Android next lets it through.
- **Nothing is lost on the way.** Once a minute the server knocks at phones that still have something new: quiet hours
  ended, the phone fell silent just after, or Google was out of reach. One knock per alert once Google took it.
- **On a lock screen, and while the screen is shared,** an alert says what happened, not which device or who.
- **A tap opens that notice on the website,** which asks for a sign-in first. The notice's id opens nothing by itself.
- **Received files** are announced by the phone itself. Files go straight between the devices, and the server must not
  learn of them.
- **A finished list of files** is said by the page that copied it, for the same reason: in the tab's title, and as a
  notification if the person pressed "Tell me when it is done". Only when they are not looking, and never with a name.

## Measured

Emulator, Android 16, real Google pushes, app process gone and deep sleep forced: a security alert showed after 24
seconds (up to a minute of that is the server's check, because the test wrote the notice straight into the lab
database); a device alert was held by Android and showed 5 seconds after the phone woke. Quiet hours held one alert back
and let a security alert through; the held one followed when they ended. Not measured: a real phone, or a phone maker's
own battery manager.

## Going back

Switch the three choices off, or remove `PUSH_KEY`: connected phones still hear alerts with their presence, others when
they next connect.
