# Beacon Remote

Your own Windows computers and Android phones, reachable from a browser. Part of Beacon, maintained independently from
[Beacon View](https://github.com/builtbysai/Beacon-View).

Start with [docs/workspace.md](docs/workspace.md), then the [roadmap](docs/roadmap.md) (the one current plan, with a
handoff section for the next agent). What is live is in [deployment.md](docs/deployment.md); what still needs a device
run is the roadmap's testing queue.

## What it does today

- **One connection from the lock screen to the desktop** on a trusted Windows computer: Connect shows the sign-in
  screen, the owner types their password in the viewer, and the same connection continues onto the desktop
  ([ADR 0068](docs/decisions/0068-one-continuous-console-connection.md)). Restart, wake and Wake & connect from the
  web.
- **The owner's tools, set up once:** files, clipboard, shared folder, printing, all monitors (one or all at once),
  privacy mode (local screen blanked, local input blocked), UAC prompts answered in the view.
- **Android host:** pairing, video, touch, typing, files and unattended access for the owner's own phone.
- **Attended support:** someone you invite asks, you approve each request on the device.

Sharing is always visible, with Stop on the device; control is held by one viewer under short leases; Windows still
checks every password. See [security](docs/security.md) and [architecture](docs/architecture.md).

## Develop

Requirements: Node 22, pnpm 11.9.0, Docker; stable Rust and Microsoft C++ Build Tools/Windows SDK for native Windows
builds; Android Studio's JDK and the Android SDK for the phone app. Work on a feature branch from `origin/main`.

On the shared Windows workstation, dot-source `. ./scripts/Enter-Workspace.ps1`, then use `pnpm dev:setup`,
`pnpm dev:start`, `pnpm dev:status` and `pnpm dev:stop`. Remote uses ports 3010/5174/5433 and never stops View's
processes. See [local development](docs/local-development.md).

```sh
pnpm install --frozen-lockfile
docker compose -f infrastructure/compose.yaml up -d
```

Set `DATABASE_URL` and `WEB_ORIGIN` from `apps/backend/.env.example` in your shell (startup does not load `.env`), then
run `pnpm --filter @beacon-remote/backend db:migrate`. Create a private account with `REMOTE_ACCOUNT_EMAIL` and
`REMOTE_ACCOUNT_PASSWORD` (at least 16 characters) set in the process environment, run
`pnpm --filter @beacon-remote/backend account:create`, and clear both variables afterwards. Never put passwords in
command arguments or shell history.

```sh
pnpm --filter @beacon-remote/backend dev
pnpm --filter @beacon-remote/web dev
cargo build --workspace
```

Open `http://127.0.0.1:5174`, sign in, choose Add a computer, and pair with `target/debug/beacon-remote-agent.exe pair`.
The lab tools for the end-to-end runs (tunnel, test server, `e2e.mjs`) are in `scripts/lab/`.

## Validate

```sh
pnpm check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Integration tests need `TEST_DATABASE_URL` pointing at a dedicated database whose name ends in `_test`; without it they
are skipped. The Android app: `sh ./gradlew --no-daemon :app:testDebugUnitTest :app:lintDebug` in `apps/android-host`
(see the roadmap handoff for the environment). CI runs the control-plane, native, Android and security checks on every
pull request. A green build is not device, boot, privacy or network acceptance: those need a recorded lab or device
run ([testing](docs/testing.md)).
