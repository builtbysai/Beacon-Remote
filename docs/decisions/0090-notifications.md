# 0090: Notifications

Status: accepted December 28, 2026, first part. The owner asked for a notification system: requests, security alerts,
computers going offline, a short history, and settings, without spam.

## Decision

- **One list.** What the security emails were already recorded in (`account_notices`) is the history. The website shows
  the newest 50 behind a bell, with a dot while something is new. Opening the list marks what it shows as seen.
- **Three ways to be told.** Security changes: list and always an email. Computers added or removed and new access: list,
  and an email that can be switched off. Somebody else connecting, access taken away, a computer going offline or coming
  back: the list only.
- **Offline is opt-in and slow on purpose.** Five minutes without a word from the app, the status service or the sign-in
  service; said once, and once more when the computer is back. Computers already off when it is switched on are not news,
  and a restarted server waits six minutes before it judges anyone.
- **The list decides nothing.** An entry opens a page; it approves, connects or changes nothing.

## Still to come

Push to a phone (Firebase Cloud Messaging) as a wake-up only: the app then asks the server what is current, and a request
is still answered on the authenticated consent screen. It brings per-kind switches and quiet hours, which have no meaning
for a list that makes no sound. It waits for the owner's steps in the Google console.
