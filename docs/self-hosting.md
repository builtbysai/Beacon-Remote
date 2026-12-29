# Running Beacon Remote on your own server

One server, Docker Compose, no source changes. You bring a domain name and a Linux server with a public IP. Nothing in
this folder refers to anyone else's domain, server or secrets.

## What you get

PostgreSQL, the backend, the website with its own automatic HTTPS certificate (Caddy), and a TURN relay (Coturn) for when two
computers cannot reach each other directly. The database and backend sit on a private network with no way out except
sending email, and only the website and the relay face the internet.

## Before you start

- A server with Docker and the Compose plugin, `git` and `openssl`. Linux x86-64 or arm64.
- `docker compose version` has to work, also as the user who runs `beaconctl`.
- A domain name you control, pointing at the server's public IPv4 address (an `A` record).
- Open: TCP 80 and 443 (website and certificate), UDP 443 (HTTP/3, optional), UDP 3478 and UDP 49160 to 49200 (relay).
- Resources: 1 vCPU and 2 GB of RAM is enough for a household or a small team (a few computers and a couple of simultaneous
  sessions). Video flows directly between computers when it can; the relay carries it only when it cannot, at up to 4 Mbit/s
  per session, so give the relay's network a few Mbit/s per relayed session. Disk: a few GB, growing slowly with history.

## Set up

```bash
git clone https://github.com/builtbysai/Beacon-Remote.git
cd Beacon-Remote/deploy/self-hosted
./beaconctl setup remote.example.com 203.0.113.10   # your domain and the server's public IP
./beaconctl up
./beaconctl first-admin
```

`setup` generates every secret on this server (database passwords, the session secret, the relay secret), writes them to
`.env` and `secrets/` with permissions that keep other users out, and refuses to overwrite an existing `.env`. It prints
the DNS and firewall steps. `up` builds and starts everything; the website answers once the certificate has been issued,
usually within a minute.

`first-admin` prints a one-use link that expires in 30 minutes. Open it, choose a password of at least 8 characters, and
that account is yours. Sign-up is closed afterwards: more people join only by invitation (`./beaconctl first-admin` prints a
new link) or, if you configure email, by public sign-up (below).

## Pointing computers at your server

The website you just set up is the one your computers pair with: in the Beacon Remote window enter your server address
(`remote.example.com`) when pairing, and the app remembers it. The certificate has to be publicly trusted, as the one Caddy gets
is; the apps accept no certificate of your own making. The temporary-support program and the installer
carry a default server baked in at build time. To publish builds that default to yours, build with
`BEACON_DEFAULT_SERVER=https://remote.example.com` set (see `docs/deployment.md`) and put the files in `deploy/self-hosted/downloads/`
with the manifest that `scripts/publish-download.mjs` writes; the Downloads page serves them. The official builds default to
the hosted service, so a self-hosted server needs its own build (`BEACON_DEFAULT_SERVER`).

## Email (optional)

Without email, accounts are invitation-only and password recovery is by an operator link. To enable public sign-up and
email recovery, set `RESEND_API_KEY`, `MAIL_FROM` and `PUBLIC_SIGNUP=true` in `.env`, then `./beaconctl up` again. Any other
mail provider needs a code change; none is built in.

## Connecting when nobody is there (optional)

Off at first: somebody at the computer allows each connection. To let your own computers answer unattended, also locked or
signed out, add these to `.env` and run `./beaconctl up` again. Each computer still has to be set up for it on the spot
([unattended access](unattended-access.md)).

```
SIGNIN_AUTHORITY_ENABLED=true
SIGNIN_MEDIA_ENABLED=true
```

`CONTACT_TO` is the address the contact form writes to; it needs email. `PUSH_KEY` wakes phones; it needs a Firebase project and an
Android app of your own.

## Backups, restore, updates

```bash
./beaconctl backup              # ./backups/beacon-<time>.dump, the 14 newest kept
./beaconctl restore backups/beacon-20261014T120000Z.dump
./beaconctl update              # backup, git pull, rebuild, wait until healthy
./beaconctl rollback            # back to the previous server and website
```

An update that cannot be fetched, built or applied to the database stops and leaves the old version running. If fetching stops because of a
local change to `beaconctl` (set up before December 29, 2026 with `chmod +x`), run `git checkout beaconctl && git pull` once.

Update the server before the apps on your computers: a newer app stays offline at an older server.

Keep backups somewhere else too (copy `./backups` off the server on a schedule). Updates are forward-only for the database:
if a new version changed the schema and you need to go back, run `rollback` and then `restore` the backup `update` made just
before. `./beaconctl status` shows what is running and checks the database schema.

## Health

Compose health checks watch the database and backend; `https://your-domain/ready` answers 200 when the app and database are
reachable. `./beaconctl logs [service]` follows logs; they are size-limited and rotated by Docker.

## Secrets

A server set up before December 26, 2026 has no `REMOVAL_SIGNING_KEY`. The first `update` stops and says so without
changing what is running; run it again and the key is made. Your computers learn its public half once and accept no other,
so keep `.env` in your backups.

`.env` holds the secrets and `secrets/turnserver.conf` the relay's; both are created with `umask 077` and ignored by git. They
are the only copy: back them up with the database, and never share them. Rotating the session or relay secret ends active
sessions; delete `.env` yourself and run `setup` again only if you mean to start over (a new database password also needs the
database volume recreated).
