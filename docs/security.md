# Security boundaries

See the [October 12 public-source security review](history/security-review-2026-10-12.md)
for inspected history, CI hardening, publication settings and remaining gates.
Public source visibility does not authorize a general-consumer or media release.

Machine private keys never leave the endpoint. User-scoped DPAPI protects the
development agent's serialized identity at rest; this is not proof against a
compromised Windows user or administrator. The boot service uses a separate
presence-only key, machine-scoped DPAPI and restricted filesystem ACLs, not
shared plaintext files.

Enrollment codes are sensitive bearer invitations, delivered only to an
authenticated owner with an exact same-origin check. They expire after five
minutes and are claimed atomically. New readable workspace codes use 8 independent
base32 symbols (40 bits; [ADR 0070](decisions/0070-shorter-plain-pairing-codes.md) gives the reasoning and limits, and codes
issued as 12 symbols stay valid until they expire); each works once, and rate limits and owner/device bounds remain enforced.
Legacy bearer codes retain exact case. See [the pairing decision](decisions/0050-readable-device-pairing.md).
Signed heartbeats bind version, machine ID,
timestamp, and nonce; the server rejects forgery, stale timestamps and replay.
Revocation prevents presence immediately on the server and terminates the agent
when it next receives rejection. No desktop session is created by enrollment.

The server relays how a viewer and a computer find each other, but it cannot
pose as the computer on an unattended connection: the computer's own key vouches
for the connection, and the viewer checks it against the key it has remembered
before it answers ([ADR 0061](decisions/0061-peer-authentication-above-signaling.md)).
Approved connections are checked the same way, and refused without a proof only
once a proof was seen before or the strict setting is on. On an unattended
connection the computer also checks the browser: only a browser on the
computer's own list gets in, and the server cannot add one
([ADR 0078](decisions/0078-approve-each-browser.md)). People a person at the
computer lets in are still named by the server.

Browser session tokens are random, stored hashed, eight-hour, HTTP-only,
SameSite=Strict, Secure in production. Login and enrollment are rate-limited;
write routes require an exact Origin. Account IDs constrain every inventory and
revoke query. Camera credentials and sessions grant no computer access. Public
registration, verified email, recovery and two-step sign-in are implemented;
federation is not. Operator-issued one-use account invitations also work; see
[the invitation decision](decisions/0004-operator-account-invitations.md). Do not open this release
for general consumer use until those account lifecycle controls are reviewed.

The service issues leased `desktop:view` or `desktop:control` grants, requires
local approval or a locally enabled standing owner/helper policy and a visible
Stop sharing control, checks account/machine revocation,
and enforces one live session plus monotonic renewal expiry. Capture starts only
after peer connection and a live lease. Viewing grants confer no input access.
`desktop:control` is a separate capability, enabled by an operator switch in the
hosted alpha. Viewing alone grants no input authority. File reception and
recording have separate local permission; attended helpers cannot inherit an
owner's unattended setting. A connected person's own presses are ignored by the
windows that ask for or change permission
([ADR 0095](decisions/0095-nobody-allows-their-own-request.md)). The native adapter validates the server grant and
local permission before creating a lease.

A matching attended helper may preserve an ongoing approval through a short
browser reload. Capture stops while the viewer is absent, and recovery requires
the exact original browser login, live original helper and unchanged deadline.
Stop, lock, expiry, revocation and restart still end authorization. See
[the active reload decision](decisions/0015-active-viewer-reload-recovery.md).

Local consent acceptance or denial and its audit record commit in one PostgreSQL
statement. A failed audit insert rolls back the state transition; signaling only
acknowledges consent after that statement succeeds. An invalid or repeated
transition does not create a consent audit event. Audit acceptance records local
permission, not proof that video was decoded or viewed.

Threats to test include account isolation, pairing races, credential theft,
heartbeat replay, stale presence, forged signaling, controller collision,
session replay, held modifiers after disconnect, malicious IPC clients, UAC
boundaries, compromised updates, and signaling/relay denial of service.
Logs must exclude request bodies, cookies, pairing codes, signatures, passwords,
private keys, screen pixels, and input contents. Account deletion and retention
are implemented; broader release still needs the roadmap's acceptance. Do not claim end-to-end encryption:
WebRTC transport encryption alone does not authenticate peers against a malicious
signaling service. Installer signing and an independently authenticated update
manifest are release gates, not cosmetic checks.

Unattended work is described in [ADR 0047](decisions/0047-unattended-owner-access.md)
and the [acceptance guide](unattended-access.md). The boot service uses a distinct
presence-only credential and no IPC, launch or desktop authority. Machine-scope
DPAPI is paired with a protected SYSTEM/Administrators ACL, never used as a
substitute for an ACL. Android unattended access requires a local standing
setting, an owner policy grant, enabled accessibility and notifications, and an
unlocked screen. The screenshot API respects protected content. A missing
permission or stale lease cannot be replaced by server approval alone.

The October 30 scope adds Windows sign-in-screen control as a required future
capability, not a permission granted to the current service. See
[ADR 0048](decisions/0048-boot-login-and-restart.md): separate administrator-enabled
machine authority, owner-only scoped leases and an interactive secure-desktop
worker are required. The existing presence key retains no desktop authority.
Restart recovery requests new authorization and rejects a grant whose policy
no longer permits unattended access. Signed host process markers detect fast
host restarts; they convey no additional permission.

## Abuse protection review (November 27, 2026)

A read of every mutating backend route against its rate limit. Source review only: no load or abuse test has been run,
and nothing here was changed.

- **Global floor.** Every route is limited to 120 requests a minute per client address (`@fastify/rate-limit`, behind
  the configured private proxy network only, so a forged forwarding header does not choose the address).
- **Credentials and guessable codes are tighter.** Sign-in, account setup and recovery, sign-up and its resend, MFA
  setup/enable/disable/login, device pairing start/approve/lookup, enrollment codes, support claim and guest claim,
  account export/delete and support-link creation each have their own limit of 4 to 20 a minute (sign-up is per hour).
- **Machine-signed routes rely on the signature and the floor.** The agent and boot heartbeats and the boot and
  sign-in binding routes verify a signature from the enrolled key, a 30-second timestamp and a one-time nonce before
  they change anything, so they hold no secret an outsider can guess. The binding routes read the machine row before
  the signature is checked, so a flood from one address is bounded only by the 120 a minute floor and a database
  lookup per request. That is acceptable for the hosted alpha; a lower limit on these two routes is the first thing to
  add if the floor is ever seen to be used against them.
- **Request size.** The body limit is 4 KiB; the pairing and offer schemas are strict, so an unknown field is refused
  rather than stored.
- **Not covered here.** Distributed floods (the per-address floor does not stop many addresses), WebSocket message
  rates after a connection is accepted (bounded by the session and lease rules, not by a separate limit), and the TURN
  relay's own limits, which belong to the relay.

## Removing a computer (December 26, 2026)

Only an order signed by the server for one computer, component, key and request makes Beacon Remote uninstall itself; HTTP
statuses never do. What runs as administrator is checked against Beacon Remote's certificate while nobody can change it.
Design and limits: [ADR 0081](decisions/0081-signed-removal.md).

## Dependency advisories under review

- **GHSA-fc5q-39xc-vjpf (picomatch, high).** Present only in the development tool chain, with no published patch;
  production dependencies audit clean (`pnpm audit --prod --audit-level high` in CI). Re-review by 2026-12-31 rather
  than waive it silently; the history is in [history/development-status.md](history/development-status.md).
