# Deployment gates

The server needs `REMOVAL_SIGNING_KEY` ([ADR 0081](decisions/0081-signed-removal.md)) in the root-only
`/etc/beacon-remote/production.env`; it is there since the fourth release below. Its source is
`remote/signing/removal-signing-key.hex` in the private folder, which the encrypted backup holds. Never print it.
Computers accept no other key.

The contact form needs `CONTACT_TO`, the address its messages go to, in `/etc/beacon-remote/production-media.env`. Without
it the form says it is unavailable.

December 28, fourth release (website, Windows and Android together): `a555a824376c9dc47aa0a27519db1fcc543c42e4` (main
after PR #350: waking a phone, ADR 0091, and copying text from a picture, ADR 0092) is the current Remote production
release, published on the owner's word so both can be tested on a real phone. `PUSH_KEY` was added to
`/etc/beacon-remote/production-media.env` (the file before it is `production-media.env.before-push`); Google accepted a
validate-only send from the server. All four checks passed. Nobody was connected and no pairing code was waiting. Backup
success, rollback tags `rollback-f956a4f7`, migration 046 applied, verify passed, about 22 seconds down, `/health` and
`/ready` 200, no backend errors, ten health checks passed. Downloads last, all from `41c90b08`, byte-identical as served.
Previous manifest kept as `manifest.json.edee2c62`. Not run: a real phone, and a push to a production device.

December 28, third release (website, Windows and Android together): `f956a4f72fef4e1138acdc4bec4eeb3e28abb768` (main
after PR #348: notifications on the website, ADR 0090, and the administrator prompt only with the app in front) came
before it. All four checks passed. Nobody was connected and no pairing code was waiting. Backup
success, rollback tags `rollback-0bb6250f`, migration 045 applied, verify passed, about 22 seconds down, `/health` and
`/ready` 200, no backend errors, ten health checks passed. Downloads last, all from `edee2c62`, whose app code is the
release's, byte-identical as served. Previous manifest kept as `manifest.json.bd4aa57c`. On the lab computer the prompt
followed the app's window coming to the front and was shown in full; that it waits while the app is behind another
window was not reproduced there.

December 28, second release (website, Windows and Android together): `0bb6250f323f7c6cfec6c6af8b4069f5cb7fd3c8` (main
after PR #347: adding a device by one address, settings in three tabs, the event log, ADR 0088 and 0089) came before
it. All four checks passed. Nobody was connected and no pairing code was waiting. Backup success,
rollback tags `rollback-6f925cd7`, migration 044 applied, verify passed, about 22 seconds down, `/health` and `/ready`
200, no backend errors, ten health checks passed. Downloads last, all from `bd4aa57c`, whose app code is the release's.
The files served by the site are byte-identical to the built ones. Previous manifest kept as `manifest.json.2736547c`.
Not run: several real displays, a real camera, a physical phone, a new device added through the address on a real
network, and no signed-in visit had written to the production event log when this was recorded.

December 28, first release (website, Windows and Android together): `6f925cd7e8dc96883e51a3aa169489608ff84430` (main after
PR #346: several displays, a calmer viewer, camera, contact form, ADR 0087) came before it. All
four checks passed. Nobody was connected and no pairing code was waiting. Backup success, rollback tags
`rollback-3984e2cb`, migration 043 applied, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend
errors, ten health checks passed. Downloads last, all from `2736547c`, whose app code is the release's:
`BeaconRemoteSetup-2736547c.exe` (SHA-256 `81bce65c…`), its update zip and `BeaconRemoteHost-2736547c.apk` (SHA-256
`7bbe2079…`). The files served by the site are byte-identical to the built ones. Previous manifest kept as
`manifest.json.78d53785`. Not run: several real displays, a real camera, a physical phone, a real contact email.

December 27, sixth release (website, Windows and Android together): `3984e2cb18030f287014311ccfd6e862208de624` (main after
PR #338: a session survives a restart of the phone's app, ADR 0086) came before it. All four checks passed. Nobody was connected and no pairing code was waiting. Backup success, rollback tags `rollback-ba646a11`, no
new migration, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend errors, ten health checks
passed. Downloads last, all from `78d53785`, whose content is the release's: `BeaconRemoteSetup-78d53785.exe` (SHA-256
`fa81bdb4…`), its update zip and `BeaconRemoteHost-78d53785.apk` (SHA-256 `ac3dfd27…`). The files served by the site are
byte-identical to the built ones. Previous manifest kept as `manifest.json.b6abf3bf`. The owner's PC runs
it, services included. Not run: a physical phone.

December 27, fifth release (website, Windows and Android together): `ba646a115c1412628c4ab2b33eff8ad49011542b` (main after
PR #336: short network drops no longer end a session, the Windows window closes to the tray, shorter texts)
came before it. All four checks passed on its content. Nobody was connected and no pairing code was
waiting. Backup success, rollback tags `rollback-dcf59ea5`, no new migration, verify passed, about 22 seconds down,
`/health` and `/ready` 200, no backend errors, ten health checks passed. Downloads last, all from `b6abf3bf`, whose app
code is the release's: `BeaconRemoteSetup-b6abf3bf.exe` (SHA-256 `5046fcf9…`), its update zip and
`BeaconRemoteHost-b6abf3bf.apk` (SHA-256 `971ecea1…`, the first new Android app since `92610474`). The files served by
the site are byte-identical to the built ones. Previous manifest kept as `manifest.json.a361ef89`. The owner's PC runs
it, services included. Not run: a physical phone, as viewer or as host.

December 27, fourth release (website): `dcf59ea54533038e25ae34c0f0f2994a3ecb5eaa` (main after PR #334: a phone keeps its
connection through slow moments, Back returns to the page) came before it. All four checks
passed on its content. Nobody was connected and no pairing code was waiting. Backup success, rollback tags
`rollback-02a78f0b`, no new migration, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend
errors, ten health checks passed. Downloads unchanged (`a361ef89`, Android `92610474`). Before it, an Android emulator
with Chrome 159 held one connection to the test VM for 7 minutes. Not run: a real phone.

December 27, third release (backend, web and Windows downloads): `02a78f0b9c60b31cab6da51bdb59677c50d10254` (main after
PR #333: touch, the pointer, sound, a log of errors and crashes, calmer pages) came before it.
All four checks passed on its content. Nobody was connected and no pairing code was waiting. Backup success, rollback
tags `rollback-1ec6eb0a`, migration 042 applied, verify passed, about 22 seconds down, `/health` and `/ready` 200, no
backend errors, ten health checks passed. Downloads last: `BeaconRemoteSetup-a361ef89.exe` (SHA-256 `c6b12354…`) with its
update zip; no Windows code changed between it and the release. The files served by the site are byte-identical to the
built ones. Previous manifest kept as `manifest.json.5c6cf5e4`. The Android app stays `92610474`. Not run: sound captured
on a real computer; a crash of the Windows program reaching the log.

December 27, second release (backend, web and server alerts): `1ec6eb0af1031c6aa22c980ea4f35da4c22e7eb7` (main after PR
#331: emails that say what changed, ADR 0084) came before it. All four checks passed on its
content. Nobody was connected and no pairing code was waiting. Backup success, rollback tags `rollback-7558a874`,
migration 041 applied, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend errors, ten health
checks passed. A simulated outage on the server, with its own state folder and nothing sent, wrote one email for two
failures and one for the recovery. Downloads unchanged. Not run: the emails in real Gmail and Outlook.

December 27, first release (backend, web and Windows downloads): `7558a874` (main after PR #330: both ends record what
first ended a connection) came before it. Downloads: `BeaconRemoteSetup-5c6cf5e4.exe` (SHA-256 `d667975e…`) with its
update zip. The sign-in service on a computer gets the new records only when the new installer runs there. Rollback tags
`rollback-9b8a4bf9`. Not run: a real phone; the cause of the short connections below is still open.

December 26, ninth release (website): `9b8a4bf95d449b7f3a4a46cf1be32c6f725bef2d` (main after PR #328: nothing over a live
picture, sessions can be minimized, a computer without network is waited for, an open page loads a newer one) came
before it. All four checks passed on its content. Nobody was connected and no pairing code was
waiting. Backup success, rollback tags `rollback-9490a9fc`, no new migration, verify passed, about 21 seconds down,
`/health` and `/ready` 200, no backend errors, ten health checks passed. Downloads unchanged (`91c942ec`, Android
`92610474`). Pages opened before this release cannot update themselves: close and open them once. Not run: a real phone.
Open: six sign-in connections to a computer with two displays each ended after about 2.5 seconds; cause not known.

December 26, eighth release (backend, web and Windows downloads): `9490a9fc89513ea53cc658ddee63bda35b336759` (main after
PR #326: all displays in one picture, ADR 0041; a terminal closed as it starts leaves no shell running) came before it. All four checks passed on its content. Nobody was connected and no pairing code was waiting.
Backup success, rollback tags `rollback-5e10441d`, no new migration, verify passed, about 23 seconds down, `/health` and
`/ready` 200, no backend errors, ten health checks passed. Downloads last: `BeaconRemoteSetup-91c942ec.exe` (SHA-256
`82e3337b…`) with its update zip; no Windows code changed between it and the release. The files served by the site are
byte-identical to the built ones. Previous manifest kept as `manifest.json.497b990a`. The Android app stays `92610474`.
This installer reports where each display is, which servers before this release refuse: going back means putting the
previous manifest and installer back too. Not run: two real displays in one picture.

December 26, seventh release (backend, web and Windows downloads): `5e10441ddc0b2d507d1040c79711e865c0cac3da` (main after
PRs #324 and #325: restart by a person you allow, ADR 0083; a calmer viewer; Stop at the computer stays stopped; emailed
confirmations wait for a press) was the Remote production release before. Rollback tags `rollback-c6c18620`, migration
040, about 22 seconds down, ten health checks passed. Downloads: `BeaconRemoteSetup-497b990a.exe` (SHA-256 `9291d536…`).

December 26, sixth release (backend, web and Windows downloads): `c6c186202da70c62e4c85b9932731c7b8be4426f` (main after
PRs #321, #322 and #323: a terminal and tunnels on the owner's connection, ADR 0080 and 0082; Cancel ends a pairing code;
the site moves smoothly, installs as an app and starts offline) was the Remote production release before. All four checks
passed on its content. Nobody was connected and no pairing code was waiting. Backup success, rollback tags
`rollback-625dd62c`, no new migration, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend
errors, ten health checks passed. Downloads last: `BeaconRemoteSetup-8ec0770f.exe` (SHA-256 `2e53fb5a…`) with its update
zip; no Windows code changed between it and the release. The files served by the site are byte-identical to the built
ones. Previous manifest kept as `manifest.json.d88d1e0f`. The Android app stays `92610474`. Not run on the live site: a
terminal, a tunnel, installing the site on a real phone.

December 26, fifth release (website only in effect): `625dd62c892d7be34987e621ab2151b6691d0ea2` (main after PR #320: after
Revoke or Uninstall the browser says at once that access was removed) was the Remote production release before. Backup
success, rollback tags `rollback-61605455`, no new migration, verify passed, about 22 seconds down, ten health checks
passed. The Windows downloads stay those of the fourth release.

December 26, fourth release (backend, web and Windows downloads): `61605455bc2706df585fe24368918d5d277deba7` (main after
PRs #317 and #318: the causes of the flaky CI, and removal only on the server's signed order, ADR 0081) was the
Remote production release before. All four checks passed on it. The key was added first, piped over ssh; backup success; rollback
tags `rollback-6bffee0d`; no new migration, verify passed, about 23 seconds down, `/health` and `/ready` 200, no backend
errors, ten health checks passed. `/api/removal-key` answers with the key that is built into the programs. Downloads last:
`BeaconRemoteSetup-d88d1e0f.exe` (SHA-256 `e928c419…`) with its update zip, from the same source as the release; the files
served by the site are byte-identical to the built ones. An older release starts with the extra setting in place, but then
sends no signed orders, so newer computers would wait. The VM checks are in the description of PR #318. Not run: a
removal through the live site, a physical computer, the self-update from an earlier version.

December 26, third release (relay, backend, web and Windows downloads): `6bffee0dab33a30caca29f4d0ba668bf8195cb43` (main
after PR #315: the relay is divided between the connections that use it, ADR 0079) was the Remote production
release before, one connection on. Backup first (success). The relay went first: release folder of the same name under
`/etc/beacon-remote/turn/releases`, its network made again as `br-remote-turn`, `beacon-remote-relay-limit.service`
enabled and active (128 Mbit/s). Checked on the live relay: random bytes delivered between two allocations, private
addresses and a wrong secret refused; View's relay kept running. Way back: `down` with the new compose file, `up -d` with
`d9b7bc38…`, and disable the limit service. The website followed: rollback tags `rollback-efa97651`, no new migration,
verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend errors, ten health checks passed. Downloads
last: `BeaconRemoteSetup-ee9553ec.exe` (SHA-256 `8f46ae91…`) with its update zip; only a web test and a README changed
between it and the release. The files served by the site are byte-identical to the built ones. On the lab VM, through a
lab relay with a 2 Mbit/s total: a window of random noise used 13.6 Mbit/s before the limit held and 2.3 after, at 2
pictures a second; short interruptions brought the share from 2 to 1 Mbit/s and it was back at 2 after about 50 seconds;
the relayed connection held for over 12 minutes. Not run: a relayed session on the live site, several relayed computers at
once outside the server's own tests, the relay's processor use under load, a real lossy network. Previous manifest kept
as `manifest.json.9af902d1`.

December 26, second release (backend, web and Windows downloads): `efa97651c807b0b39cf6953f20fec9c2f8b5cbb9` (main after
PR #313: the computer approves each browser, ADR 0078) was the Remote production release, one connection on. Backup
first (success); rollback tags `rollback-70507b88`; migration 039 (two tables, two columns), verify passed, about 22
seconds down, `/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health
checks passed. Downloads, after the website: `BeaconRemoteSetup-9af902d1.exe` (SHA-256 `acc7a044…`) with its update zip;
only one line of website text changed between it and the release. The files served by the site are byte-identical to the
built ones. On the lab VM: an unapproved browser waits and gets no picture; a server that vouches for a browser by itself
is refused by the computer; approval at the computer through Windows' prompt, and from an approved browser; removal, also
with the old approval sent again; and setup from
nothing, where the browser approved during setup connects and one approved before it is new again. An app older than this installer refuses the new website's signed answer, so it has to be
updated first; production had no accounts and no computers. Not run: a session on the live site, the
browser question inside the setup button (its administrator step was run directly), the self-update, a phone, a physical computer, and a relayed connection. The Android host is still
`BeaconRemoteHost-92610474.apk`. Previous manifest kept as `manifest.json.2bc7d612`.

December 26 (backend, web and Windows downloads): `70507b88c7d0c53da2511c8f95c9110ab97b6f46` (main after PR #310: several
people on one computer, ADR 0076; permissions per person, ADR 0077; address book, two-sided files, ending when unused,
warnings, declined requests recorded) was the Remote production release, one connection on. The owner approved the
switch. An earlier try the same night, with `900a4900`, was rolled back, and `e74128fa` was prepared but never switched
on. Backup first (success); rollback tags `rollback-117b7cc`; migrations 035 to 038, rehearsed before on a local
database with production's schema; verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend errors,
`current` and `DEPLOYED_RELEASE` repointed, nine health checks passed. Downloads, after the website:
`BeaconRemoteSetup-2bc7d612.exe` (SHA-256 `301f291f…`) with its update zip; only server code and documents changed between
it and the release. The files served by the site are byte-identical to the built ones. On the lab VM this installer passed
with the owner and a guest connected, a limited guest, and control handed over. Not run: a session on the live site, the
self-update, a physical computer, and a relayed connection. The Android host is still `BeaconRemoteHost-92610474.apk`.
Previous manifest kept as `manifest.json.078c5ae7`.

December 25, sixth release (web only): `117b7cc6e11464c9404dfc6677bb703150b927d1` (main after PR #302: public `/privacy`
and `/terms`) was the Remote production release. The backend keeps running on the unchanged `39a0c80` image,
re-tagged. Backup first (success); rollback tags `rollback-39a0c80`; both pages, `/ready`, `current` and
`DEPLOYED_RELEASE` checked, nine health checks passed. The backend image was not rebuilt: the server's downloads from the npm
registry were too slow twice.

December 25, fifth release (backend and web only): `39a0c80dd2e9380f0b26654a6a6177f5fa548a86` (main after PR #300:
passkeys, Google, emailed sign-in links and passwords, ADR 0075). Backup first (success); rollback tags
`rollback-078c5ae`; migration 033, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend errors,
`current` and `DEPLOYED_RELEASE` repointed, nine health checks passed. `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` were
added to `/etc/beacon-remote/production-media.env` just before. The live sign-in page offers all four ways and its Google
button leads to Google with the registered callback. Not run on the live site: a completed Google sign-in, a passkey on a
physical device, and an emailed link. Downloads are still those of `078c5ae7`.

December 25, fourth release (backend, web and Windows downloads): `078c5ae7499288054c0e3c837b33d508fa451656` (main after
PR #295: unattended connections prove the computer, ADR 0061; questions stay in one window; temporary support connects
again) was the Remote production release, one connection on. Backup first (success); rollback tags
`rollback-b690be0`; migration 032 (three added columns), verify passed, about 23 seconds down, `/health` and `/ready`
200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks passed, restore drill passed. The
website and server went out before the installer. A computer set up before this release is refused until unattended
access is removed and set up again there; production had no computers. Downloads: `BeaconRemoteSetup-078c5ae7.exe`
(SHA-256 `54f17d89…`) with its update zip. On the lab VM this exact build, installed over `f0395378`, passed: the
administrator prompt approved with Yes through the view, locked and unlocked Connect with the identity checked, a
declined prompt, sound, folder, camera and latency (71 ms median, p90 97 ms, software encoder). The nine temporary
support scenarios passed on `f0395378`, and a picker closing with its connection on `d9182593`, both the same source
but for that picker fix. Not run: first-time setup on the live site, the self-update, a printer picker, and any physical
computer. The Android host is still `BeaconRemoteHost-92610474.apk`. Previous manifest kept as `manifest.json.b690be08`.

December 25, third release (backend, web and Windows downloads): `b690be083e56616ff3ade5339dcaf120e8a9750d` (main after
PR #293: setup in one go, ADR 0074; a compressed installer; no skipped video frames) was the Remote production
release, one connection on. Backup first (success); rollback tags `rollback-cc956fc`; no new migration, verify passed,
about 22 seconds down, `/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine
health checks passed, restore drill passed. The website went out before the installer, which it must: only this website
handles the `#pair=` address the new host opens. Downloads: `BeaconRemoteSetup-b690be08.exe` (12.6 MB, SHA-256
`f21a32c8…`) with its update zip. On the lab VM this exact build, installed over `cadf462e`, passed locked and unlocked
Connect, a declined UAC prompt, sound, folder, camera and latency (70 ms median, p90 102 ms, software encoder). A
first-time setup ran there on `cadf462e` with the lab's address built in: 2 min 43 s from opening the installer to the
unattended button, about a minute of it Edge's own first-use screens, then 6 s for the administrator half. Not run: an
accepted administrator prompt (the VM's user is no administrator; that half ran through its administrator login),
sign-up on the live site, the self-update, and any physical computer. The Android host is still
`BeaconRemoteHost-92610474.apk`. Previous manifest kept as `manifest.json.cc956fcd`.

December 25, second release (backend, web and Windows downloads): `cc956fcd5a486e53832786de3c4d2092a6915a07` (main after
PR #290: small frames are also sent on a data channel, ahead of Chrome's 64 Hz clock) was the Remote production
release, one connection on. Backup first (success); rollback tags `rollback-7a5bd97`; no new migration, verify passed,
about 22 seconds down, `/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine
health checks passed. The website went out before the installer, which it must: an older page ends the connection when a
computer offers `fastFrames`. Downloads: `BeaconRemoteSetup-cc956fcd.exe` (SHA-256 `b5435387…`) with its update zip. On
the lab VM this exact build passed locked and unlocked Connect, a declined UAC prompt, sound, folders, camera, a folder
through a lock, and latency (68 ms median, p90 94 ms, software encoder; 954 of 971 copies first). Afterwards a fresh
backup and the restore drill passed. Not run: the self-update from `7a5bd97f`, a lossy link, and any physical computer.
The Android host is still `BeaconRemoteHost-92610474.apk`. Previous manifest kept as `manifest.json.7a5bd97f`.

December 25 (backend, web and Windows downloads): `7a5bd97f248a2cae07f3c31ba2d83081484e867b` (main after PR #289: a
shared folder and the tools come back after a lock or a UAC prompt, one picture copy fewer without a graphics card, the
`picture-on-card` switch, off by default) was the Remote production release, one connection on. Backup first
(success); rollback tags `rollback-3a25d37`; no new migration, verify passed, about 21 seconds down, `/health` and
`/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks passed. Downloads:
`BeaconRemoteSetup-7a5bd97f.exe` (SHA-256 `fcb60008…`) with its update zip. On the lab VM this exact build passed locked
and unlocked Connect, a declined UAC prompt, sound, folders, camera, a folder through a lock, and latency (82 ms median,
p90 101 ms, software encoder). Not run: the self-update from `3a25d373`, `picture-on-card`, and any physical computer.
The Android host is still `BeaconRemoteHost-92610474.apk`. Previous manifest kept as `manifest.json.3a25d373`.

December 24 (backend, web and Windows downloads): `3a25d373893f211ab18d56eddb78841094d66fb3` (main after PR #275:
clean Windows runtime, lower latency, Connect waits for a starting computer, read-write folders, the viewer's camera,
keys reach a UAC prompt; the network broker is in the source but not in this build) was the Remote production
release, one connection on. Backup first (success); rollback tags `rollback-9261047`; no new migration, verify passed,
`/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks passed.
The backend was stopped for a minute or two longer than needed: `docker compose run` read the rest of a script piped
over SSH as its own input. Give each compose command `</dev/null`, or copy the script over first. Downloads:
`BeaconRemoteSetup-3a25d373.exe` (SHA-256 `fe953011…`) with its update zip. On the lab VM this exact build passed
locked and unlocked Connect; `b2aa968a`, the same source, also passed a declined UAC prompt, sound, folder, camera and
latency (75 ms median, software encoder). Not run: the self-update from `92610474`, and any physical computer. The
Android host is still `BeaconRemoteHost-92610474.apk`: PR #282's change waits for a run on the Pixel. Previous manifest
kept as `manifest.json.92610474`.

November 30 (backend, web and downloads): `926104746a8aa1994dce486d0d9dcd2b482a6424` (main after PR #245: keyframe
requests answered; also stage 4a's unused wire module and the Android update/network change, not yet in an APK) is the
current Remote production release, one connection on. Backup first (success); rollback tags `rollback-ff5372a`;
migrate clean (no new migration), verify passed, backend and web up, `/health` and `/ready` 200, no backend errors,
`current` and `DEPLOYED_RELEASE` repointed, nine health checks passed. Downloads: `BeaconRemoteSetup-92610474.exe`
(SHA-256 `819e4b40…`, lab-checked as `8e11303f`: lock to desktop, latency, all monitors) with its update zip; the Android
host unchanged (`20c9008c…`); previous manifest kept as `manifest.json.ff5372a2`.

November 30 (backend, web and downloads): `ff5372a2c196d410ebb75f467be2604439d7e315` (main after PR #240: the owner's
desktop at its own resolution, up to 4K) is the current Remote production release, one connection on. Backup first
(success); rollback tags `rollback-9649620`; migrate clean (no new migration), verify passed, backend and web up,
`/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks passed.
Downloads: `BeaconRemoteSetup-ff5372a2.exe` (SHA-256 `f38d55cc…`, lab-checked as `41c86187`: each of three monitors at
its own size, then all at once; keystroke to picture 270 ms median) with its update zip; the Android host unchanged;
previous manifest kept as `manifest.json.96496209`.

November 30 (backend, web and downloads): `96496209cca80ce59c77d2c00dd5e7e4f261f4d5` (main after PR #239: all monitors
at once, a fresh hardware encoder starts with a keyframe) is the current Remote production release, one connection on.
Backup first (success); rollback tags `rollback-0ff334b`; migrate clean (no new migration), verify passed, backend and
web up, `/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks
passed. Downloads: `BeaconRemoteSetup-96496209.exe` (SHA-256 `51b6df6b…`, lab-checked as `b1d1d586`: unlocked Connect to
picture 3.2 s, all three monitors at once) with its update zip; the Android host unchanged (`20c9008c…`); previous
manifest kept as `manifest.json.0ff334b6`.
November 30 (backend and web only): `0ff334b66dd6e8105475cd1f8527801ee9f5d4f9` (main after PR #234: wake requests by
long poll, server side) is the current Remote production release, one connection on. Backup first (success); rollback
tags `rollback-4d82355`; migrate clean (no new migration), verify passed, backend and web up, `/health` and `/ready`
200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks passed. Downloads, published
later the same day once timed on the lab laptop (the viewer's Connect reached the computer 5 ms later; unlocked
Connect to picture 5.2–5.8 s over three runs, from ~6.3 s): `BeaconRemoteSetup-0ff334b6.exe` (SHA-256 `fd046212…`)
with its update zip; the Android host unchanged (`20c9008c…`); previous manifest kept as `manifest.json.4d82355c`.

November 30 (backend, web and downloads): `4d82355c86bd46f3f93b419aa2c2de505bac908a` (main after PR #232: one process
from the lock screen to the desktop, the handoff retired with continuity on, an `other-user` state, Switch user followed
to the sign-in screen) is the current Remote production release, one connection on. Backup first (success); rollback
tags `rollback-7d4d96e`; migrate ran migration 031 (and the widened 030), verify passed, backend and web up, `/health`
and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, nine health checks passed. Downloads:
`BeaconRemoteSetup-4d82355c.exe` (SHA-256 `7f9c3940…`) with its update zip; the Android host is the unchanged build
(`20c9008c…`, published as `BeaconRemoteHost-4d82355c.apk`); previous manifest kept as `manifest.json.7d4d96e9`.

November 30 (early, backend, web and downloads): `7d4d96e9e93aeab6291496321865335334d0ac72` (main after PR #230:
dependable unlocked Connect, own stale session replaced, clear ending when someone else signs in) is the current Remote
production release, one connection on. Backup first (success); rollback tags `rollback-1c46f3a`; migrate clean (no new
migration), verify passed, backend and web up, `/health` and `/ready` 200, no backend errors, `current` and
`DEPLOYED_RELEASE` repointed, nine health checks passed. Downloads: `BeaconRemoteSetup-7d4d96e9.exe` (SHA-256
`28896618…`) with its update zip; the Android host is the unchanged build (`20c9008c…`, published as
`BeaconRemoteHost-7d4d96e9.apk`, Android sources unchanged since `53a2627`); previous manifest kept as
`manifest.json.1c46f3a9`.

November 29 (late night, backend, web and downloads): `1c46f3a9ba922293be539f8f93c3470891743e79` (main after PR #228,
ADR 0068 stage 3: one path for every trusted connection) is the current Remote production release, with the one
connection still on. Backup service run first (success); rollback tags `rollback-6d9a7bd` for backend, web and backup;
old backend stopped, migrate ran clean (no new migration), schema and role verification passed, backend and web up,
public `/health` and `/ready` 200, no backend errors, `current` and `DEPLOYED_RELEASE` repointed, all nine health
dry-run checks passed. Downloads: the sign-in build `BeaconRemoteSetup-1c46f3a9.exe` (SHA-256 `dafb5421…`, with its
zip for the signed update feed) and the Android host `BeaconRemoteHost-1c46f3a9.apk` (byte-identical to `53a2627f`'s,
the Android code being unchanged; signer `003eaaad…`); the previous manifest and signature are kept beside them as
`manifest.json.53a2627f` / `manifest.sig.53a2627f`.

November 29 (night, web only): `6d9a7bdcdd1356b196fef2a517e0ab9a9c16a074` (main after PR #221: the viewer-drawn
pointer, automatic clipboard, drop to send, Wake & connect) — web container only on the `53a2627` backend; backup first,
rollback tag `beacon-remote-web:rollback-53a2627`, health 200, nine checks passed.

November 29 (night, backend, web and downloads; owner approved "deploy to production and do whatever is needed" and
"turn on the continuous connection and everything"): `53a2627f07bbb2d095320df005e3d2a154f823e8` (main after PR #220)
is the current Remote production release, **with the new system on**: `SIGNIN_AUTHORITY_ENABLED`,
`SIGNIN_MEDIA_ENABLED` and `CONSOLE_CONTINUITY_ENABLED` are `"true"` in the release image map. Backup service run first
(success); rollback tags `rollback-c0145dd` for backend, web and backup; old backend stopped, migrate ran clean, schema
and role verification passed, backend and web up, public `/health` and `/ready` 200, no backend errors, `current` and
`DEPLOYED_RELEASE` repointed, all nine health dry-run checks passed. Nothing was paired to production at the time (one
account, both computers revoked), so no installed host was affected. Downloads now carry the sign-in build of the same
commit: `BeaconRemoteSetup-53a2627f.exe` (SHA-256 `04b7af62…`), its zip for the signed update feed, the Android host
`BeaconRemoteHost-53a2627f.apk` (`20c9008c…`, signer `003eaaad…`, the key the Pixel's installed app uses; the October
manifest's `9572944d…` belonged to an older key), and the current code-signing certificate (`56f2b823…`) with its trust
script; `manifest.json` and `manifest.sig` were written last. Rollback: retag the `rollback-c0145dd` images,
`up -d --no-deps backend web`, repoint `current` to `c0145dd`; the October installers are still in `downloads/`, but the October `manifest.json` was replaced, not kept (nothing installed depended on it).

November 29 (evening, web only): `c0145dd03b9a7fa6e777eb5a1dbff852364d6f71` (main after PR #217: one-time tools,
privacy mode, monitor switching, the calm sign-in tier and the prompt Desktop title) is the current Remote production
release. Only the web container changed (the protocol change is viewer-to-computer only; the backend does not use it);
the backend and backup images are the unchanged `93c00ac` build re-tagged to this release. Backup service run first
(success), rollback tag `beacon-remote-web:rollback-93c00ac`, public `/health` and `/ready` 200, `current` and
`DEPLOYED_RELEASE` repointed, all nine health dry-run checks passed. One connection and Windows sign-in access stay off
in production.

November 29 (web only): `93c00ac065257dae888d0b4a0698aad8d2ee9643` (main after PR #215, latency work) is the current
Remote production release. Only the web container changed; the backend and backup images are the unchanged `1440e65`
build re-tagged to this release. Backup service run first, rollback tag `beacon-remote-web:rollback-1440e65`, public
`/health` and `/ready` 200, `current` and `DEPLOYED_RELEASE` repointed, all nine health dry-run checks passed. One
connection and Windows sign-in access stay off in production.

November 29 (early, backend and web): `1440e65a15750c2afd9186cd07c0f6bb12b6a64b` (main after PR #214) is the current
Remote production release: one-connection features (relay, live permissions, clipboard, shared folder, print), the wake
retry fix and the host-window and input fixes. No new migration (migrate ran clean; schema and role verification
passed). Backup service run first; rollback tags `rollback-e37e164` for backend, web and backup; old backend stopped,
backend healthy, web up, public `/health` and `/ready` 200, `current` and `DEPLOYED_RELEASE` repointed, all nine health
dry-run checks passed, no backend errors. One connection and Windows sign-in access stay off in production
(`CONSOLE_CONTINUITY_ENABLED` and the `SIGNIN_*` flags are unset), so the new sign-in signaling paths are not reachable
there.

November 28 (late evening, web only): `e37e164db63b7fdd80839ec70d598af11d433e1c` (main after PR #209, faster first
picture) is the current Remote production release. Only the web container changed; the backend and backup images are
the unchanged `976d358` build re-tagged to this release. Backup service run first, rollback tag
`beacon-remote-web:rollback-976d358`, public `/health` and `/ready` 200, `current` and `DEPLOYED_RELEASE` repointed,
all nine health dry-run checks passed. One connection and Windows sign-in access stay off in production.

November 28 (evening, backend and web): `976d35829ab4ab5a3cca2879c2d0b2be24a648e2` (main after PR #206) is the current
Remote production release. Encrypted backup and restore drill passed first; rollback tags `rollback-1fce954` for
backend, web and backup; old backend stopped, migration 030 (additive: the `owner-desktop` endpoint state) applied,
schema and role verification passed, backend healthy, web up, `/health` and `/ready` 200, new bundle served, health dry
run passed, no backend errors. One connection (ADR 0068) and Windows sign-in access stay off in production
(`CONSOLE_CONTINUITY_ENABLED` and the `SIGNIN_*` flags are unset).

November 28 (web only): `1fce954eaa69714641c8994f7df470459f15d0e2` (main after PR #199, R06 admission fixes) is the current
Remote production release; backend and backup images are the unchanged `12c7a81` build re-tagged. Encrypted backup
first, rollback tag `beacon-remote-web:rollback-3301951`, `/health` and `/ready` 200, new bundle served, health dry run
passed.

November 28 (later, web only): `33019517fd1275a2c62fecadd77de3976edb9a9e` (main after PR #197) is the current Remote
production release. Only the web container changed (open Windows sign-in from an ended viewer, presence-paced desktop
fallback, restart wake); the backend and backup images are the unchanged `12c7a81` build re-tagged to this release.
Encrypted backup first, rollback tag `beacon-remote-web:rollback-12c7a81`, public `/health` and `/ready` 200, the new
bundle served, health dry run passed. Windows sign-in access stays off in production.

November 28 (backend and web, owner approved: "push and merge and deploy everything that can be"):
`12c7a810d5c217f10f7f6a74c852e5197912e872` (main after PR #195) is the current Remote production release. Encrypted
backup and the restore drill passed first; rollback tags `rollback-c095bd5` for backend, web and backup; the old
backend stopped, `migrate` and `verify` passed (identity schema and application role), backend healthy and web up,
public `/health` and `/ready` 200, the served bundle is the new build, the health script's dry run passed every check,
then `current` and `DEPLOYED_RELEASE` were repointed. Windows sign-in access stays **off** in production
(`SIGNIN_AUTHORITY_ENABLED` / `SIGNIN_MEDIA_ENABLED` unset in the release image map) until repeat lab runs and the
restart test pass. Rollback: `up -d --no-deps backend web` with the `rollback-c095bd5` images retagged, repoint
`current` to the `c095bd5` release; the new migrations are additive. Host builds (Windows installer, Android) were not
published in this rollout.

November 24 (web only, owner approved): `c095bd54c48f185e92cdb11b46b27be6a79f3ddb` is the current Remote production
release: the redesigned web frontend (new design system, tabbed inspector, card lists, pairing panel). Only the web
container changed; the backend stays on the unchanged `975fc76` image (re-tagged). Encrypted backup first (service
succeeded), rollback tag `rollback-dc42802`, health, readiness and served assets checked.

November 22 (second web-only rollout, owner approved): `dc42802f1fbfd7aa40721df307f51fb869a25299` is the current Remote
production release: the viewer's instant local press ripple. Only the web container changed (backend stays on the
`975fc76` image, re-tagged); backup first, rollback tag `rollback-38251937`. Production's ICE transport policy was
checked and is already `all` (direct first, relay as fallback), so no configuration change was needed.

November 22 (web only, owner approved): `38251937c72b4ae12c9924e6e316b3bd26538346` is the current Remote production release:
the viewer's performance diagnostics (control round trip, jitter buffer, decode time) and the unknown-message
tolerance. Only the web container changed; the backend stays on the unchanged `975fc76` image (re-tagged to this
release). Encrypted backup first, rollback tag `rollback-57e57bb`, health and served assets checked. The test stack's
web is on the same build. The phone build (`7fe90e68`, one merged "Connect without asking" setting) is installed on the
Pixel only.

November 21 (fourth rollout, web only): `5da796f0142c77e68f9515c6308b78d6d09d7ef8` is the current Remote production release:
the computers page and inspector are back to their original look, the viewer keeps its rebuilt layout, and Unlock is
offered only at the lock screen. Only the web container changed; the backend stays on the unchanged `975fc76` image
(re-tagged to this release). Encrypted backup first, rollback tag `rollback-4061636`, health and served assets checked.

November 21 (third rollout of the day, web only): `4061636fafefb04077a30223cafe1925affb6feb` is the current Remote production
release. Only the web container changed (the rebuilt viewer and computers page); the backend image is the unchanged
`975fc76` build, re-tagged to this release so the operations wrapper finds it, and keeps running. Encrypted backup
first, rollback tag `rollback-975fc76`, public health and the served assets checked.

November 21 (second rollout of the day): `975fc76fab3bd19541b7cc2f9a55f23bea6ea9db` replaced `104e005` as the current Remote
production release (new phone-made pairing routes, viewer and workspace redesign, no schema change), with an encrypted
backup first, rollback tags `rollback-104e005`, migrate and schema/role verify passed, both containers healthy, and the
public health, readiness, served assets and the new `/api/device-pairing/start` route checked.

November 21 manual rollout (owner-authorized, "wipe the database and rollout the new"): `104e005a8cb5038b1ebb28b1f321cb678e2803c6`
is the current Remote production release, after an encrypted backup (passed), rollback tags `rollback-5e8d5c5` for
the predecessor `5e8d5c5`, the predecessor backend stopped, migrate and schema/role verify passed (no schema change
needed), backend and web recreated, and public health, readiness and the served web assets checked. The owner asked for
the database to be cleared; every table that holds accounts, computers, sessions, enrollments, audit events and support
data was already empty (0 rows) before the rollout, so nothing was deleted. Rollback is the documented one: retag
`rollback-5e8d5c5`, `up -d --no-deps backend web` without `--build`, repoint `current`. Beacon View's containers were
not touched.

October 12 (evening) manual rollout: merged main
`410a7d19cb0eec2fc0032b8c3e09854b8d4f699a` (PR 34: ADRs 0021-0024) is the current
Remote production release, after encrypted backup/integrity check, rollback tags
`rollback-74a4e6e`, additive migrations 005-008, schema/role verification and public
health/readiness for both products. The owner then authorized going live, so production
now runs with sessions, remote control and the dedicated relay enabled: the backend reads
`SESSION_SECRET`, `CONTROL_ENABLED`, `TURN_URLS`, `TURN_SECRET` and `ICE_TRANSPORT_POLICY`
from root-only `/etc/beacon-remote/production-media.env` through the compose override
`/etc/beacon-remote/production-media.override.yaml` (outside Git). Include that override on
every compose command that recreates the backend, or media silently turns off. Predecessor
`74a4e6e` images are tagged for rollback; the additive schema is compatible with it.

October 12 manual rollout: exact feature-branch source
`74a4e6e4d6573836c3da6dfc766b4c84c90c02e7` is the current Remote
production release, media disabled, after local control-plane validation,
encrypted backup/integrity, isolated restore, schema/role verification, and
both products' HTTPS health/readiness. The predecessor `4ea7ad9` images remain
tagged for rollback. See [the October 12 record](history/validation-2026-10-12.md).

Previous manual rollout on October 11: exact merged main
`4ea7ad97eac00ca6b8b33f7c168aa34e5a2f4d28` replaced ff452ff with media disabled,
after local control-plane checks, encrypted backup/integrity, isolated restore,
migration/role verification and both products' HTTPS readiness. ff452ff images
remain tagged for rollback. See validation-2026-10-11.md. Historical release
details below retain earlier evidence; they do not identify today's current link.

The private-alpha control plane is deployed at `https://remote.builtbysai.com`.
The approved interface now runs exact release
`ff452ffe66dd600e9a7b18d12fccc08ac970a7d6`, with encrypted pre-rollout backup,
schema/role verification, public health and real browser account acceptance.
Production media remains disabled; the prior release/images are retained.
See [the interface validation](history/interface-validation-2026-10-10.md).
Exact hosting release `771b4081f2243b214e4333058a07ce5a6466badb` passed production
schema/role verification, public HTTPS health/readiness and encrypted OCI backup,
integrity and separate-database restore verification. Its independent daily backup
timer is enabled. Runtime release `2c8f944c5e44ff765baa1671a70ea9202b9b688c`
also passed public native Windows enrollment, online/offline presence, restart
and revocation using a temporary account. The testing account is provisioned;
local attended viewing works, while production viewing/control remain unavailable.
Keep existing Caddy/PostgreSQL/Coturn
services and Beacon View rollback releases intact.

`infrastructure/oracle/compose.yaml` supplies the isolated production containers.
Use a root-owned mode-0600 environment file outside the checkout containing
independent random hex `REMOTE_ADMIN_PASSWORD` and `REMOTE_DB_PASSWORD` values.
Never use development passwords. The private subnet is 172.30.88.0/28; inspect
existing Docker/host routes for overlap before creating it. The shared external
`beacon-edge` frontend network and View's Caddy product-import support must exist
before starting Remote's web container. Install the reviewed `edge.caddy` fragment
into View's root-owned products directory and validate/reload Caddy gracefully.
The DNS A record is DNS-only to match the existing direct TLS deployment.

Deploy only a validated exact commit under `/opt/beacon-remote/releases/<sha>`.
Run one backend instance per Remote database. Stop the previous instance before
starting its replacement; overlapping or rolling backend replicas are unsupported.
The backend acquires a database-scoped session advisory lock before recovery;
duplicates fail without ending the owner's grants. Its dedicated ownership
connection must go directly to PostgreSQL or through a session-preserving proxy,
not transaction pooling. Budget one connection in addition to the request pool's
maximum of eight. Detected ownership connection loss stops the backend immediately;
the normal restart policy may then start a replacement.
Startup atomically ends persisted live view grants and records interruption
events before listening. It fails closed if recovery cannot commit. Existing
native leases expire independently; reconnect requires a new request and local
approval. This also releases busy computers after an abrupt process crash.
Build backend/migrate/verify/web images, start PostgreSQL, explicitly run `migrate`
then `verify`, and start backend/web only after both pass. The application role
must be non-superuser with no role/database-creation rights. Retain the previous
release/images for rollback; do not use `compose down` or delete data volumes.
See [the hosting decision](decisions/0003-isolated-oracle-control-plane.md).

Use a separate PostgreSQL database/role and private network; bind backend only
inside that network. Route a dedicated HTTPS origin through Caddy and require
`WEB_ORIGIN` to match it exactly. No PostgreSQL or development HTTP ports should
be public. Set production Secure cookies; restrict proxy trust to the known
proxy network, configure rate limiting for actual client IPs, and add CSP,
frame-ancestors, HSTS and static asset headers. Use WSS for later signaling.
Assign memory/CPU limits, health checks, bounded logs and restart policy.

## Shared relay address mapping

The existing Coturn 4.6.3 service needs a concrete relay address. A wildcard
`relay-ip` maps same-server public peers to a zero address and CreatePermission
returns `403`. The isolated mapping reproduction returned `200` with a concrete
relay address; a subsequent Windows/Chrome synthetic test selected relay/relay
and decoded frames. This does not prove distinct-network desktop acceptance.

The override also pins official Coturn 4.13.0 by digest. The previously installed
4.6.3 is covered by the maintainer's
[mapped-loopback bypass advisory](https://github.com/coturn/coturn/security/advisories/GHSA-w4hf-cr3w-6h79).
Isolated checks on 4.13.0 accepted concrete mapping and rejected ordinary IPv4
and IPv4-mapped IPv6 loopback permission requests, including an IPv6 allocation.
The updated shared service reports 4.13.0 and both products' health/readiness
passed. The prior mapping-only override is retained at
`/etc/beacon-remote/turn-relay.override.pre-4.13.0.yaml` for emergency rollback;
that older image is not an acceptable consumer-release baseline.

Install `infrastructure/oracle/turn-relay-entrypoint.sh` and
`turn-relay.override.yaml` as root-owned, mode-0644 files under
`/etc/beacon-remote/`. The wrapper resolves the existing single-network container's
IPv4 on each start and fails closed for wildcard, loopback, IPv6 or multiple
addresses. It preserves the original arguments, credentials and peer protections.
No port, paid resource or View repository change is needed.

Validate and apply only Coturn with the existing protected environment:

```sh
sudo docker compose --project-name beacon-secureview-cloud \
  --env-file /etc/beacon/production.env \
  -f /opt/beacon/app/infrastructure/cloud/compose.yaml \
  -f /etc/beacon-remote/turn-relay.override.yaml config --quiet
sudo docker compose --project-name beacon-secureview-cloud \
  --env-file /etc/beacon/production.env \
  -f /opt/beacon/app/infrastructure/cloud/compose.yaml \
  -f /etc/beacon-remote/turn-relay.override.yaml up -d --no-deps coturn
```

Include this override in future shared relay maintenance. Applying the original
Compose file alone to Coturn removes the wrapper and restores the prior mapping
failure; that command is also the rollback. Retain the original files and never
print rendered Compose configuration or container command lines containing
secrets. A Coturn replacement interrupts its allocations; preserve app services
and verify both products' health/readiness afterward.

## Encrypted recovery

OCI's signed-in bucket page verified approximately 33.57 KiB usage against its
20 GiB free combined object/archive allowance; the existing `beacon-backups`
Standard bucket is private. Use a separate `beacon-remote` Restic prefix and a new
independent encryption password. Only ephemeral host backup operations receive
the existing OCI S3 credentials; backend/frontend never receive them. Do not
initialize, prune or change the existing View repository or enable its timers.

Root's Remote environment adds `REMOTE_BACKUP_REPOSITORY`,
`REMOTE_BACKUP_PASSWORD`, `REMOTE_BACKUP_ACCESS_KEY_ID` and
`REMOTE_BACKUP_SECRET_ACCESS_KEY`. Supply these without displaying values.
Build the operations backup/restore images; run `backup init`, `backup run`, and
`backup check`. Then run `restore-check` with
`REMOTE_ALLOW_ISOLATED_RESTORE=RESTORE_A_SEPARATE_DATABASE` while writes are
quiesced. It creates only the fixed new `beacon_remote_restore_check` database,
refuses any existing target, checks restored schema/aggregates without printing
contents, and removes only the target it created. Never restore over live data.

The initial backup policy refuses dumps over 32 MiB and retains daily/weekly/monthly
snapshots within a small fraction of the verified free storage. Larger data or
other bucket growth requires fresh quota/billing review. Restic encrypts before
upload; successful dump completion is checked before stdin is backed up. Keep
the encryption key and recovery credentials outside the VM as well, protected
for the owner, so losing the VM does not destroy the recovery path. Install the
new Remote-only timer after the host backup/restore drill passes, and verify its
status. A root-owned `current` symlink selects the validated Remote release.

Apply migrations explicitly and verify schema, establish encrypted backups and
an isolated restore drill, then deploy a validated exact commit. Verify HTTPS,
database readiness, login, pairing, signed presence, revocation, restart and
Beacon View health independently. Do not reuse local test passwords. General
consumer access additionally requires the account lifecycle/security gates in
`security.md`. Never expose an unfinished input/capture endpoint.

## Release order for the November 2026 candidates

Source only; nothing here has been deployed. Roll out in this order and stop at the first failed check:

1. Back up and test a restore, then apply migrations 023-029 ([migrations](../apps/backend/migrations)) and verify the schema.
2. Deploy the backend and web build first. The backend accepts the optional `peer` proof beside a host's offer and lists
   each computer's public identity key; both are ignored by older hosts and viewers, so this step is safe on its own.
3. Then ship signed host builds (Windows installer, Android). A host that signs before the backend is updated would have
   its offers rejected for the unknown `peer` field.
   3a. A Windows host now offers a `ui_tree` permission, and a viewer that does not know that scope rejects the whole
   permission-options message (and with it the other live requests). Deploy the web build and protocol with step 2,
   before any host built from this commit is installed.
4. Strict identity stays a per-browser opt-in until every computer a person uses has an updated host.
5. Rollback is the previous image set; the new migrations are additive. Hosts keep working unsigned.

## Operator invitation

After migration, an operator may run the compiled
`apps/backend/dist/apps/backend/scripts/create-invitation.js` inside the backend
image with its existing restricted database environment. Capture the output
privately: it is a bearer invitation and must not enter operational logs or chat.
Open the generated HTTPS URL for the owner; the fragment is removed immediately.
The owner enters and submits their password themselves. Invitations expire after
30 minutes and cannot be reused. Reloading the setup page discards the token;
issue a replacement if needed. This does not enable general registration.

## Weekly restore drill

November 15, 2026: production operations use the guarded
`/usr/local/sbin/beacon-remote-compose` wrapper from
`infrastructure/oracle/beacon-remote-compose.sh`. Install it root-owned mode 0750
with the matching backup/restore units before enabling their timers. It selects
the current release's exact image override after private media/data-service
overrides, so a new source symlink cannot silently run an older operations image.
The release must contain a matching `SOURCE_REVISION` and generated
`compose.release-images.json`. Capture a new backup after migrations, then run
the scheduled restore drill: a pre-migration backup intentionally fails a schema
comparison with the newly migrated live database. Both updated jobs passed on
November 15. Empty account tables are valid after the requested reset.

`beacon-remote-restore-drill.timer` runs `restore-check` every Sunday at 05:30 UTC (after the 04:30 backup). It
restores the latest encrypted backup into the fixed throwaway database, checks that the restored schema matches the
live one and that accounts survived, then drops only what it created. Counts are not compared because the live
service keeps changing (guest accounts expire); run the manual check below while writes are quiesced for that.
Install once, after building the operations images (`docker compose build backup restore-check`):

```
sudo cp infrastructure/oracle/beacon-remote-restore-drill.{service,timer} /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now beacon-remote-restore-drill.timer
sudo systemctl start beacon-remote-restore-drill.service   # first drill now; see journalctl -u beacon-remote-restore-drill
```

## Health alerts

`beacon-remote-health.timer` runs `infrastructure/oracle/beacon-remote-health.sh` every five minutes. It checks the
site's `/ready`, the backend, web, database and relay containers, disk space (85%), the TLS certificate (14 days),
the last database backup (36 hours) and relay quota pressure (coturn refusing allocations). A problem is mailed after
two failures in a row as one email for everything that fails, again when another check joins, once a day while it lasts,
and once when everything passes ([0084](decisions/0084-emails-that-say-what-changed.md)). Mail uses the backend's Resend
key and sender from `production-media.env` and goes to the address in `/etc/beacon-remote/alert-to` (mode 0600, one
line). Install once:

```
echo owner@example.com | sudo tee /etc/beacon-remote/alert-to && sudo chmod 600 /etc/beacon-remote/alert-to
sudo cp infrastructure/oracle/beacon-remote-health.{service,timer} /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now beacon-remote-health.timer
sudo HEALTH_DRY_RUN=1 bash infrastructure/oracle/beacon-remote-health.sh   # print every check, send nothing
sudo HEALTH_FORCE_FAIL=disk bash infrastructure/oracle/beacon-remote-health.sh   # run twice to test the mail path
```

It watches Beacon Remote only; Beacon View has its own monitor. It cannot report that the whole server is down.

The current local source formats alerts as HTML plus the full original plain
text using the adjacent `render-alert.py` (Python 3 standard library). Keep that
file with the health script in the matching checkout during release. Its renderer
has no credentials/network access; the existing shell sender owns the provider
call. This change has not been installed on the server. Local preview/unit checks
do not prove live alert delivery; retain the explicit deployment acceptance step.
