# Beacon Remote

Your own Windows computers and Android phones, reachable from a browser. Part of Beacon, maintained independently from
[Beacon View](https://github.com/builtbysai/Beacon-View).

[What it does and how far it is proven](docs/features.md) · [Roadmap](docs/roadmap.md) ·
[What is live](docs/deployment.md) · [Working on it](docs/workspace.md)

## What it does

- **One connection from the lock screen to the desktop** of your own Windows computer: sign in, answer administrator prompts and
  press Ctrl+Alt+Del in the view. Wake it, restart it, and it reconnects.
- **Tools:** files and folders, clipboard with text, pictures and files, a shared folder, printing, sound, this device's
  camera, recording, chat, a terminal, a tunnel to a port, all monitors or a single window, and a privacy screen.
- **Android phones:** view, touch, type, send files, copy text out of the picture and wake from sleep.
- **Several people** in one session with one driver, permissions for each person, and history and alerts for the owner.
- **Support** for someone else, without installing: they allow each request on their own computer.

Most of this is tested on a virtual PC and an emulator only. The [inventory](docs/features.md) says which.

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

Open `http://127.0.0.1:5174`, sign in, choose Add a device, and pair with `target/debug/beacon-remote-agent.exe pair`.
The lab tools for the end-to-end runs (tunnel, test server, `e2e.mjs`) are in `scripts/lab/`.

## Validate

```sh
pnpm check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Integration tests need `TEST_DATABASE_URL` pointing at a dedicated database whose name ends in `_test`; without it they
are skipped. The Android app: `sh ./gradlew --no-daemon :app:testDebugUnitTest :app:lintDebug` in `apps/android-host`. CI runs the control-plane, native, Linux, Android and security checks on every
pull request. A green build is not device, boot, privacy or network acceptance: those need a recorded lab or device
run ([testing](docs/testing.md)).
