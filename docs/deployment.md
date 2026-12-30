# Deployment

What is live, how a release is made, and the rules for the server. Older records are in git history before December 28, 2026
(`git log -p -- docs/deployment.md`).

## Live now

| Part                                 | Version                                                                             | Since                        |
| ------------------------------------ | ----------------------------------------------------------------------------------- | ---------------------------- |
| Website and server                   | `c315dec596106b87fd7c161f8085bc7e895022ea`                                          | December 30, 2026, 22:18 UTC |
| Windows, Android and Linux downloads | `c315dec5`                                                                          | December 30, 2026, 22:18 UTC |
| Relay                                | `infrastructure/oracle/remote-turn` from `6bffee0dab33a30caca29f4d0ba668bf8195cb43` | December 2026                |

## Making a release

The owner decides when. Website, server, Windows, Android and Linux go out together. Stop at the first check that fails.

1. Merge with all five checks green. Build the signed apps from the merged content (`Beacon-Android.ps1 -Action Build`,
   `Build-DevelopmentHost.ps1 -SignInMedia -RequireSigning`) and the Linux package (`scripts/build-linux.sh`, in the image of
   `scripts/linux-builder.Dockerfile`), and try them on the virtual PC, the emulator and a Linux desktop.
2. Run `beacon-remote-backup.service`. Unpack the exact commit in `/opt/beacon-remote/releases/<sha>`, write
   `SOURCE_REVISION` and `compose.release-images.json`, and build the backend, web and backup images.
3. On the server, apart from the connection to it, run the release's `infrastructure/oracle/beacon-remote-release.sh <sha>`. The
   site keeps answering. It stops by itself, with the old version running, when somebody is connected or pairing, a database
   question is stuck, or a step fails:
   - tags the running images `rollback-<sha>`;
   - runs `migrate` (only what the database has not had, table `applied_migrations`) and `verify` beside the running server;
   - starts the new website beside the old one, then stops the old one;
   - starts the new backend beside the old one. It stands by, since only one may serve the database, and takes over the moment the
     old one stops. The website holds requests meanwhile;
   - asks `/ready` ten times a second and prints how many were not answered and the longest wait;
   - moves the `current` link and writes `DEPLOYED_RELEASE`.
4. A connection to a computer goes through the backend and ends when it stops: that is why nobody may be connected. `--anyway`
   goes on regardless, only on the owner's word.
5. `/ready` and `/health` answer 200, no errors in the backend's log, all health checks pass.
6. Publish the downloads last: files first, `manifest.sig`, then `manifest.json`. Keep the old manifest as
   `manifest.json.<app>`. Compare every file as served with the built one.
7. Add a record below and update **Live now**.

**Migrations** only add, because the old server runs beside them. What takes something away goes out one release after the code that
stops using it. A migration that cannot do without a stop says so in a line `-- needs the server stopped: why`; a test holds
the others to it. Such a release stops the backend first, and the owner hears of it beforehand.

**Going back:** start the previous release's images with its own Compose files. The older backend runs on the newer schema. Put the old manifest and its signature back for the downloads. Never use `compose down` and never
delete a volume.

Every Compose command names, in this order: the release's `infrastructure/oracle/compose.yaml`,
`/etc/beacon-remote/production-media.override.yaml`, `/etc/beacon-remote/runtime-data-services-image.override.yaml` and the
release's `compose.release-images.json`. Without the media override, connections turn off silently. Without the image map, an
old image starts. The number at the end of a container's name changes with each release: find it by its service. `/usr/local/sbin/beacon-remote-compose` does this for the timers. Give each command `</dev/null` when it runs
over SSH: `compose run` otherwise swallows the rest of the script.

## Latest releases

**December 30, 22:18 UTC** (website, Windows, Android and Linux together, one commit): `c315dec596106b87fd7c161f8085bc7e895022ea`: what the lab laptop showed
([407](https://github.com/builtbysai/Beacon-Remote/pull/407), 0123, 0124), what a real tablet showed ([408](https://github.com/builtbysai/Beacon-Remote/pull/408)), and a picture no larger than it is
shown ([409](https://github.com/builtbysai/Beacon-Remote/pull/409), 0125). Five checks green. With the released files: on the lab laptop keystroke to picture 62 ms median (113 before),
the right size after three changes of the window and a new terminal; the desktop of the virtual PC and of the virtual Linux computer in the page; the signed Android app installed and opened on a real
tablet, the rest of it tried there with the development build of 408. No migration. The site was asked 61 times during the switch, all answered, the longest wait 0.34 s; no backend errors, the health
checks passed. Eight files byte-identical as served. Not run: a phone on mobile data, waking by push, the owner's PC. Back: images `rollback-5df3c71f`, manifest `manifest.json.5df3c71f`.

**December 30, 17:05 UTC** (website, Windows, Android and Linux together, one commit): `5df3c71fd92c49a308cbf55c1cdfecd3b1087b9c`: a window for each monitor (0122), copies into a chosen folder, copies and a shared folder on Linux
([404](https://github.com/builtbysai/Beacon-Remote/pull/404)), copies that arrive on Android ([405](https://github.com/builtbysai/Beacon-Remote/pull/405), 0119). On the owner's word. Five checks green. With the released files: the desktop of the
virtual PC in the page, and a file of 42 MB and a folder of 402 files from it to the virtual Linux desktop, equal SHA-256. The signed Android app was installed and opened; its copies were tried with
the development build of the same code. No migration. The site was asked 59 times during the switch, all answered, the longest wait 0.37 s; no backend errors, eleven health checks passed. Eight files
byte-identical as served. Not run: any physical device. Back: images `rollback-ef08439d`, manifest `manifest.json.ef08439d`.

**December 30, 15:08 UTC** (website, Windows, Android and Linux together, one commit): `ef08439d804e91132da4c069dd93670a1fca11ef`: devices that reach each other, the design ([400](https://github.com/builtbysai/Beacon-Remote/pull/400), 0119), releases
without a stop and the support email ([401](https://github.com/builtbysai/Beacon-Remote/pull/401)), copies between computers ([402](https://github.com/builtbysai/Beacon-Remote/pull/402)), Check fixes and tunnel pages on Android ([403](https://github.com/builtbysai/Beacon-Remote/pull/403), 0121). On the owner's word.
Five checks green. With the signed files on the virtual PC: desktop, Files, and a tunnel to `localhost` that no longer waits two seconds. The first release without a stop: 60
migrations, the site asked 50 times meanwhile, all answered, the longest wait 2.05 s; no backend errors, eleven health checks passed. Eight files byte-identical as served.
Not run: any physical device. Back: images `rollback-1790976d`, manifest `manifest.json.1790976d`.

**December 30, 02:24 UTC** (website, Windows, Android and Linux together, one commit): `1790976d700f5cbd1690f207076e1b13aacf9d59`: why a computer is gone ([396](https://github.com/builtbysai/Beacon-Remote/pull/396), 0117), Check
([397](https://github.com/builtbysai/Beacon-Remote/pull/397), 0118), one encoded picture for several viewers ([398](https://github.com/builtbysai/Beacon-Remote/pull/398), 0116), and the repair of the outage below ([399](https://github.com/builtbysai/Beacon-Remote/pull/399)). On the owner's word. Five checks
green. With the signed files: three viewers together at 19 frames a second and Check on the virtual PC, a connection with control on the virtual Linux desktop.
Android's code is that of the last release; it was built, not tried again. Migration 060, about 22 seconds down, `/ready` and `/health` 200, no backend errors,
eleven health checks passed. Eight files byte-identical as served. Back: images `rollback-b155db43`, manifest `manifest.json.b155db43`.

**Outage, December 30, 00:15 to 02:06 UTC.** The site did not answer, or hardly. PostgreSQL guessed the cost of the phone prompts question far too high and
compiled 249 functions for it at every run; the question itself takes half a millisecond. A compilation cannot be stopped and needs much memory: several at once
filled the database's 512 MB and held all eight connections. The health check mailed the owner at 00:20; nobody working on Beacon looked at that alarm. A release at
01:57 stopped the backend, and its migration then waited for the same questions, so the site was fully down until the old version was started again at 02:06. Repaired:
no compilation, a question ends after 30 seconds, a migration waits 10 seconds at most, and the check `database-stuck`. The database's load went from about 35 % to
under 1 %. No data was lost.

**December 29, 22:14 UTC** (website, Windows, Android and Linux together, one commit): `b155db4378b3f59ae930d8b2f8e2ce14d0e04ff4`: an approval lasts until the
session ends, also when the viewer ([389](https://github.com/builtbysai/Beacon-Remote/pull/389)), the phone ([390](https://github.com/builtbysai/Beacon-Remote/pull/390)) or the computer ([392](https://github.com/builtbysai/Beacon-Remote/pull/392)) loses its network; a removed phone pairs again ([391](https://github.com/builtbysai/Beacon-Remote/pull/391)); a crash of the
Windows sharing program when a connection came back, found while trying the first signed build and repaired before release ([393](https://github.com/builtbysai/Beacon-Remote/pull/393)). On the owner's word. Five checks
green. With the signed files: the virtual PC updated by itself with its sign-in service, back after 40 s without network; Android updated over the last release and
opened; the Linux package installed, connected and came back after 15 s. About 40 seconds down. Back: images `rollback-1f021f01`, manifest `manifest.json.b1781249`.
At 22:56 UTC `GOOGLE_DRIVE_ENABLED=true` was added, after the owner saved a file to a real Drive from the test site; the settings before it are in `production-media.env.before-drive`.

**December 29, 17:15 UTC** (website, Windows, Android and Linux together): `1f021f018473e97c3fe316ebd9474c5dd5f28099`: own servers repaired and run whole ([381](https://github.com/builtbysai/Beacon-Remote/pull/381), [386](https://github.com/builtbysai/Beacon-Remote/pull/386)), the
troubleshooting helper ([382](https://github.com/builtbysai/Beacon-Remote/pull/382)), SSH and VNC from the page ([383](https://github.com/builtbysai/Beacon-Remote/pull/383)), Linux computers ([384](https://github.com/builtbysai/Beacon-Remote/pull/384)), and one roadmap ([385](https://github.com/builtbysai/Beacon-Remote/pull/385)). For
connections through the relay the browser has its own login, so a computer with many network adapters no longer takes every place. On the owner's word.
Five checks green. The apps are built from `b1781249`; the one later change is in the website and server only. With that signed build: the virtual PC
updated, a new browser approved, connected; the virtual Linux desktop installed, asked, connected. Android's source is that of the last release.
Backup at 17:14:10 UTC, rollback tags `rollback-04aa751c`, migration 059, verify passed, about 45 seconds down, `/health` and `/ready` 200, no backend
errors, ten health checks passed. Downloads last, eight files byte-identical as served. Previous manifest `manifest.json.ddd0740f`. Not run: any
physical device, and a relayed connection on the live site.

**December 29, 08:37 UTC** (website only): `04aa751c8933579d43b347464e49bc9b9de0ed8e`: the owner's Pulse favicon
([374](https://github.com/builtbysai/Beacon-Remote/pull/374)) and a darker End button ([380](https://github.com/builtbysai/Beacon-Remote/pull/380)). The apps' source is that of `ddd0740f`, so the downloads stay. On the
owner's word. Four checks green. Backup at 08:36:08 UTC, rollback tags `rollback-6445b85e`, verify passed, about 28 seconds down,
`/health` and `/ready` 200, no backend errors, ten health checks passed; the new favicon is served.

**December 29, 08:18 UTC** (website, Windows and Android together): `6445b85e0b4f5c518811c94f8d642871641d63aa`: support by link and an
installer that adds the computer ([373](https://github.com/builtbysai/Beacon-Remote/pull/373)), pointing and drawing ([376](https://github.com/builtbysai/Beacon-Remote/pull/376)), own network only and switching devices, and less data on
a limited line ([378](https://github.com/builtbysai/Beacon-Remote/pull/378)), "Without asking" only for a known browser, readable fields in every form, and starting with Windows after a
new install ([379](https://github.com/builtbysai/Beacon-Remote/pull/379)). Administrator prompts for another person ([371](https://github.com/builtbysai/Beacon-Remote/pull/371), [375](https://github.com/builtbysai/Beacon-Remote/pull/375)) are in it, switched off, as is Google Drive. On the
owner's word. Four checks green. The apps are built from `ddd0740f`, the same tree. On the virtual PC with that signed build: removal,
install with a code, connect. The signed Android app opens on the emulator; its connections were tested with the debug build. Backup at
08:15:44 UTC, rollback tags `rollback-33cd99ff`, verify passed, about 37 seconds down, `/health` and `/ready` 200, no backend errors, ten
health checks passed. Downloads last, seven files byte-identical as served. Previous manifest `manifest.json.33cd99ff`. Not run: any
physical device.

**December 29, 04:47 UTC** (website, Windows and Android together, one commit): `33cd99fff607a843af91111f1a15b7a31f48dc46`: Windows
prompts on the phone ([366](https://github.com/builtbysai/Beacon-Remote/pull/366)), back after a crash, and Files and Terminal without the picture ([367](https://github.com/builtbysai/Beacon-Remote/pull/367)), files to a phone
that carry on ([368](https://github.com/builtbysai/Beacon-Remote/pull/368)), asleep and off said apart ([369](https://github.com/builtbysai/Beacon-Remote/pull/369)), weak lines, several viewers and programs' questions
([370](https://github.com/builtbysai/Beacon-Remote/pull/370)). On the owner's word. Four checks green. On the virtual PC with the signed build: update, connect, 24 pictures a
second, three viewers. The signed Android app starts on a fresh emulator; its alerts were tested with the debug build of the
same source. Backup at 04:35:37 UTC, rollback tags `rollback-02a324ab`, verify passed, about 22 seconds down, `/health` and
`/ready` 200, no backend errors, ten health checks passed. Downloads last, the zip, installer, app, manifest and signature
byte-identical as served. Previous manifest `manifest.json.89f056b8`. Not run: any physical device.

**December 29, 00:20 UTC** (website, Windows and Android together): `02a324aba67727da035687ea877eecb9550ddac8`: crash reports from the
Android app, off until switched on ([354](https://github.com/builtbysai/Beacon-Remote/pull/354)), and the last record
([365](https://github.com/builtbysai/Beacon-Remote/pull/365)). On the owner's word. Four checks green; the signed Android app updated
over the last one on the emulator, its switch is off at first, goes on, and the app starts again. The Windows source is that of
`b64632f5`, so the virtual PC was not run again. Backup at 00:18:42 UTC, rollback tags `rollback-1ed6730d`, verify passed, about 21
seconds down, `/health` and `/ready` 200, no backend errors, ten health checks passed. Downloads last, from `89f056b8` (the same tree as
the release), seven files byte-identical as served. Previous manifest `manifest.json.b64632f5`. Not run: a real phone, and a report seen
in Google's console.

**December 29, 00:03 UTC** (website, Windows and Android together): `1ed6730d5c26755b30b4508c0771f16c953d95f4`: health and power ([357](https://github.com/builtbysai/Beacon-Remote/pull/357)), documents
([358](https://github.com/builtbysai/Beacon-Remote/pull/358)), a vanished viewer ([359](https://github.com/builtbysai/Beacon-Remote/pull/359)), empty files and full disks ([360](https://github.com/builtbysai/Beacon-Remote/pull/360)), staying online ([361](https://github.com/builtbysai/Beacon-Remote/pull/361)), signed removal
([362](https://github.com/builtbysai/Beacon-Remote/pull/362)), connection details ([363](https://github.com/builtbysai/Beacon-Remote/pull/363)), a picture that gives way ([364](https://github.com/builtbysai/Beacon-Remote/pull/364)) and Google Drive, switched off ([355](https://github.com/builtbysai/Beacon-Remote/pull/355)). On
the owner's word. Tests: 98 server, 292 website, all Windows and Android. On the virtual PC with the signed build: update,
approve a browser, sign in, files with equal checksums, lock and unlock, terminal, back after a cut of 90 seconds, removal
that left nothing. It found that a terminal took 26 seconds to open; now 3. Known: one unlock within 15 seconds of a cut did
not go through. Backup at 00:00:04 UTC, rollback tags `rollback-b5cf3bfc`, verify passed, about 22 seconds down, `/health` and
`/ready` 200, no backend errors, ten health checks passed. Downloads last, from `b64632f5` (the app sources equal the
release's), seven files byte-identical as served. Previous manifest `manifest.json.a29207e0`. Not run: any physical device,
a real Google Drive.

**December 28, fifth release** (website, Windows and Android together): `b5cf3bfc668feec4b18a92ef96472076d1ad5b09`, main after
the detail pass ([351](https://github.com/builtbysai/Beacon-Remote/pull/351)), dependencies
([352](https://github.com/builtbysai/Beacon-Remote/pull/352)), a phone that asks only once
([353](https://github.com/builtbysai/Beacon-Remote/pull/353)) and playing a recording
([356](https://github.com/builtbysai/Beacon-Remote/pull/356)). On the owner's word. Backup at 16:14:38 UTC, rollback tags
`rollback-a555a824`, migrations applied, verify passed, about 22 seconds down, `/health` and `/ready` 200, no backend errors, ten
health checks passed. Downloads last, all from `a29207e0`, seven files byte-identical as served. Previous manifest
`manifest.json.41c90b08`. Not run: any physical device.

**December 28, fourth release:** `a555a824376c9dc47aa0a27519db1fcc543c42e4` with apps `41c90b08`: waking a phone and copying text
from a picture. Rollback tags `rollback-f956a4f7`, previous manifest `manifest.json.edee2c62`.

## The server

`infrastructure/oracle/compose.yaml` runs the website, backend and PostgreSQL on a private network (172.30.88.0/28). Only Caddy,
which View owns, faces the internet; it reaches the website over the shared `beacon-edge` network and loads
`edge.caddy` from its products folder. Check and reload Caddy gracefully, then check both products. No database or plain HTTP
port is public.

- The backend takes a lock on its database at start; a second one stands by until the first stops. It needs one direct PostgreSQL connection beside its
  pool of eight, not one through transaction pooling. At start it ends every open session and records why.
- The application's database role is no superuser and cannot create roles or databases.
- `WEB_ORIGIN` must match the address exactly.

Settings are files on the server, readable by root only. Never print them.

| File in `/etc/beacon-remote`                | Holds                                                                                                  |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `production.env`                            | Database passwords, backup access and `REMOVAL_SIGNING_KEY` ([0081](decisions/0081-signed-removal.md)) |
| `production-media.env`                      | Session, relay, mail, Google and push settings, and `CONTACT_TO` for the contact form                  |
| `production-media.override.yaml`            | Gives the backend the file above                                                                       |
| `runtime-data-services-image.override.yaml` | Fixes the PostgreSQL and backup images                                                                 |
| `turn/`                                     | The relay's settings, secret and releases                                                              |
| `alert-to`                                  | Who gets health mail                                                                                   |

The removal key's source is `remote/signing/removal-signing-key.hex` in the private folder. Computers accept no other key.

The relay is Remote's own Compose project ([guide](../infrastructure/oracle/remote-turn/README.md)). View's relay is separate.

## Encrypted recovery

The `beacon-backups` Standard bucket is private and within the free 20 GiB. Use a separate `beacon-remote` Restic prefix and a new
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

## Weekly restore drill

Production operations use the guarded
`/usr/local/sbin/beacon-remote-compose` wrapper from
`infrastructure/oracle/beacon-remote-compose.sh`. Install it root-owned mode 0750
with the matching backup/restore units before enabling their timers. It selects
the current release's exact image override after private media/data-service
overrides, so a new source symlink cannot silently run an older operations image.
The release must contain a matching `SOURCE_REVISION` and generated
`compose.release-images.json`. Capture a new backup after migrations, then run
the scheduled restore drill: a pre-migration backup intentionally fails a schema
comparison with the newly migrated live database.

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

## Operator invitation

After migration, an operator may run the compiled
`apps/backend/dist/apps/backend/scripts/create-invitation.js` inside the backend
image with its existing restricted database environment. Capture the output
privately: it is a bearer invitation and must not enter operational logs or chat.
Open the generated HTTPS URL for the owner; the fragment is removed immediately.
The owner enters and submits their password themselves. Invitations expire after
30 minutes and cannot be reused. Reloading the setup page discards the token;
issue a replacement if needed. This does not enable general registration.

## Deleting every account

`apps/backend/scripts/reset-account-data.sql` deletes all accounts and what belongs to them, in one transaction, and nothing
else. It is not a migration or a route. It runs only with the owner's explicit order for that database, after a backup was
restored successfully, and with both settings `beacon.account_reset_database` (the exact name) and
`beacon.account_reset_recovery` (`RESTORE_VERIFIED`). It refuses unknown tables, so a new table must be added to its list. Run
it with `psql -X -v ON_ERROR_STOP=1`.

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

`render-alert.py` makes the HTML part of the mail. It must stay beside the script.
