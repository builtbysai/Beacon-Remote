# 0119: Devices that reach each other

Status: proposed December 29, 2026. U2 is built for Windows, Linux and receiving on Android, and in test (see "As built"); G1 is not built. One design for U2 (a file straight from one computer to another) and G1 (at home without the
internet), because both need the same new part. U2 may be built from it. G1 goes to an independent security review before any code.

## Problem

A computer can only be reached. It never opens a connection itself. So a file between two computers passes through the browser twice and stops when the
page closes, and without the server nobody can reach anything.

## The common part: a link between two devices

- A **link** is a WebRTC connection between two Beacon apps of the same account. Its encryption, relay and direct ways are those of today.
- Each side proves itself with its own device key, by the chain of [0061](0061-peer-authentication-above-signaling.md): a statement over the link's number, the
  role, its own fingerprint, the other's nonce and an end time. The role is a new word, so that a statement for a viewer never opens a link, nor the
  other way round.
- Each side **already knows the other's key** before the link. The key comes from a connection the owner had with that device, never from the server.
- A link carries one purpose, named when it is made: one copy (U2) or one viewer (G1). No screen, input, terminal or port comes with a copy.
- The app that opens it runs as the signed-in Windows user, without administrator rights, and listens on no port for a copy.

## U2: one copy

1. The owner opens Files on both computers from one page. Both connections exist already: approved browser, control, files allowed.
2. The owner picks the file here and the folder there. The page gives **each computer its half of the order over its own connection**: the copy's
   random number, the other computer's key, and the file or the folder. The server sees neither names nor paths.
3. Each computer checks that this browser may do so right now, that the file or folder lies inside what it shares, and that **"Copies between my
   devices" is on**. That is a setting at the computer, off by default. Then it writes the order down for itself, protected like its other secrets.
4. Both report the number to the server, which only introduces them: same account, both there, neither removed. It passes offer and answer, and lends
   the relay within today's limits. The page says when a copy goes over the relay. A computer that takes connections from its own network only
   ([0109](0109-own-network-only.md)) uses no relay and only private addresses for a copy too.
5. The bytes go with the present file messages: parts, carrying on after a cut, SHA-256 at the end, no overwriting, no rubbish. The phone may close.
6. The receiving computer says how it ended. The bell and the phone get "Copy finished" or "Copy stopped", without the file's name.

**An order ends** when it is done, after 24 hours, with Cancel on the page or at either computer, when the file changed, when either computer or the
browser that gave it is removed, or when files or copies are switched off. Both computers show it while it runs. At most four at once and 32 waiting.

What somebody could try:

| Attempt                                        | Why it fails                                                                                                  |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| The server makes up an order                   | Orders come only over a proven connection from an approved browser                                            |
| The server introduces a stranger               | The key does not match the one in the order                                                                   |
| The server swaps the encryption's fingerprints | They are signed by the device keys                                                                            |
| An old order is played again                   | A number is used once; a finished one is remembered until its end time                                        |
| The sender sends another file, or a larger one | Size and SHA-256 are in the receiver's order as soon as the source has said them; anything else ends the copy |
| The sender names a path                        | The receiver uses only a cleaned file name inside the folder the owner picked                                 |
| Somebody takes over a computer                 | It can finish copies the owner ordered from it. It cannot order one from another computer                     |

## G1: at home without the internet

**The viewer.** A web page may not open a connection to a home address, so the Windows and Android apps show the website's pages themselves, packed in from the same
version. Windows has the part for that built in. No page is loaded from the network while offline.

**Permission, given by the computer that is opened.**

- "Reachable at home without internet" is switched on at that computer. It is off by default.
- While both are online, a known device of the owner, allowed there as in [0078](0078-approve-each-browser.md), gets a **pass**: device key, computer key, rights, and
  an end 72 hours later. The computer signs it itself, and renews it while both are online and the device is not removed. The server cannot issue one.
- **The longest time a removed device could still get in:** none, once the computer has heard of the removal. If the computer itself had no internet since, up to
  72 hours after the last renewal. Removing the device at the computer works at once.
- The computer judges by its own clock and keeps the latest time it saw. If the clock is behind that, it refuses everybody until it is online again.

**Finding each other.** The device calls into the local network. The call holds a short tag made from a secret both share and the present ten minutes. Others see
noise that changes; nobody is named. Only the computer that knows the tag answers, and only to that device.

**Talking.** TLS 1.3 where both sides show the device key they already know. No certificates of others, no own cryptography. Over it go the offer, the answer, the pass and
Stop. From there it is the connection of today, with the computer's own question first. "Without asking" holds only for a device the computer knows
([0112](0112-without-asking-only-for-a-known-browser.md)), and a second switch must allow it for home.

**The stolen phone.** Its key lies in the phone's own key store and opens only after the screen lock was passed in the last minutes. The thief also has to be in the home
network. What was removed online is refused as soon as the computer hears it.

**Afterwards.** Each offline connection is written down at the computer and shown there. When the internet is back, the computer adds it to the account's
activity: time and device, nothing else.

**Limits.** It listens only while switched on, on private addresses, and answers at most five wrong tries a minute for each address. A network joined by VPN counts as home, as in
[0109](0109-own-network-only.md).

## Rejected

- **Orders through the server.** It would see names and paths, and could make up orders.
- **Bytes stored on the server until the other computer comes.** It would hold people's files, and cost space.
- **Always-allowed links between a person's computers.** One lost computer would open all others.
- **A small web server on the computer, opened by the browser.** It needs a certificate for a home address, or an unprotected page.
- **A pass signed by the server.** Then control of the server is control of every home.
- **Announcing the computer's name in the network**, as printers do. Everybody in a café would read it.

## Built in this order

1. The link: statement, keys known beforehand, introduction by the server; a wrong key, a wrong role and an old statement are refused. Tests on both sides.
2. U2 on Windows: order, setting, one file; then folders, then Linux and Android.
3. By hand: 1 GB with a cut and a restart of either side, a full disk, the same name, Cancel, a removed computer, a removed browser, the page closed.
4. G1 only after the review: pass, call, TLS, then the viewer in the apps.

## As built (U2, Windows, Linux and Android)

- **One connection at a time is enough.** The page asks each computer it opens for its key and keeps it in that browser. The owner orders the copy at the
  computer that has the file. The other computer's half waits in the browser, for a day at most, until that computer is opened: in a second window
  at once, on a phone the next time. So nobody has to keep two connections open.
- **Where it arrives.** In Downloads › Beacon Remote, where every sent file goes. With "Choose the folder there" the other half
  waits until Files is open on that computer and a folder is chosen; the computer takes only a folder this browser may change.
- **Who may order.** Only the owner's own account. Sending needs the shared folder; receiving needs file access.
- **A browser that is removed on the site** stops being able to order at once. A copy it had already ordered goes on, for a day at most: the computer
  isn't told of the removal. "Stop copies", switching copies off, and switching off "without asking" at the computer end it at once.
- **After Stop at one side** while the other isn't reachable, the other one waits until it is told or its day is over.
- **A whole folder** collects in a hidden folder and appears under its name when all of it is there. A cut or a restart goes on at the file it was at. Links are left
  out; the most is 100,000 files, 32 levels deep, 2 GB for one file. Dates are kept.
- **The end is told** on the bell and, where alerts are on, on the phone. The page says when a copy goes over the relay.
- **A folder chosen there**, December 30, two computers on the virtual PC: 3 MB into a folder of a shared folder that may be changed, the same bytes. With a folder that is only
  read, the page offers Downloads › Beacon Remote alone.
- **Linux**, December 30: the same code, allowed with "Copies between my devices" in the app's window, which also has the Stop. What can be sent is the folder chosen for that
  session (0115). Nothing on Linux may be changed from afar, so files always arrive in Downloads › Beacon Remote.
- **Android receives**, December 30, from Android 10 on, with "Copies between my devices" in the app under Privacy, off by default. The same proof, meeting and carrying on, written
  anew in Kotlin (`Copies.kt`, `CopyAttempt.kt`, `CopyReceiver.kt`, `MediaShelf.kt`). The page orders over a channel of its own, which takes nothing but copies, and only when the
  page has shown the owner's browser key and files are allowed. It works while the phone is available; a notification shows how far it is, with Stop.
  Until a copy is whole, Android shows its files to no other app. Android's own rules differ in three things: dates are those of the arrival, empty folders are left out, and a name's
  leading dots go.
- **Android sends**, built January 1, not yet proven on a tablet. A phone shares no folder, so the page does not name a file: it asks the phone, and the phone
  shows "Choose a file to send". The person there picks one file in the system picker; cancelling it ends that copy. The phone then makes the offer as `device_copy.rs`
  does, with the same proof, and sends the file's bytes from where the other device is, carrying on after a cut and checked with SHA-256 at the end (`CopySender.kt`).
  It reads the file only over a proven connection and lets go of the picker's grant once the copy is over. It sends one file, never a folder.

## Questions for the review

1. Is 72 hours right, between an outage over a weekend and a removal nobody hears?
2. Should a known device ever get in without a question while offline?
3. May the tag's secret be the same for all of one computer's devices, or one each? One each is proposed: removing a device then ends it.
4. Is one screen unlock within some minutes enough on the phone, or must it be asked for each time?
