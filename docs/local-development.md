# Local development

Node 22.13 or later in version 22, pnpm 11.9.0 and Docker. For the Windows apps: stable Rust and Microsoft's C++ Build Tools
with the Windows SDK. For the phone app: Android Studio's JDK and the Android SDK.

## Run the website and server

```powershell
. ./scripts/Enter-Workspace.ps1
pnpm install --frozen-lockfile
pnpm dev:setup
pnpm dev:start
pnpm dev:status
pnpm dev:stop
```

| Service    | Remote                              | View, never touch |
| ---------- | ----------------------------------- | ----------------- |
| API        | 127.0.0.1:3010                      | 3000              |
| Website    | 127.0.0.1:5174                      | 5173              |
| PostgreSQL | 127.0.0.1:5433, `beacon-remote-dev` | 5432              |

- An occupied port stops the start; nothing is moved or closed. Stop ends only what this launcher started and leaves
  PostgreSQL running.
- Logs are in `REMOTE_DEV_STATE_DIR`. Restart after changing the backend.
- Connections are off in this setup. Use a fixture below for those.
- After changing `packages/protocol`, run its build before using it elsewhere: packages are copied, not linked.
- If the launcher was killed, `dev:status` shows its old number. Look before removing its `owner.json`; it never ends a program
  by a saved number.
- A local account: `pnpm --filter @beacon-remote/backend exec tsx scripts/temporary-account.ts create`.

## Fixtures

Each starts its own server on its own ports with a throwaway schema in `beacon_remote_test`, and removes that schema at the
end. All run with `pnpm --filter @beacon-remote/backend exec tsx scripts/<name>.ts`.

| Script                | For                                                                                                     |
| --------------------- | ------------------------------------------------------------------------------------------------------- |
| `lab-development`     | The full lab: real apps on the virtual PC and the emulator ([scripts/lab](../scripts/lab/README.md))    |
| `input-development`   | A real session with this computer on 3011 and 5175. Every request needs Allow by hand                   |
| `host-development`    | The host window with a real, throwaway pairing on 13011. No screen sharing                              |
| `support-development` | Temporary support: prints a support link                                                                |
| `trusted-e2e`         | Trusted access from pairing to forget. `E2E_LOCAL_REVOKE=1` and `E2E_HOLD_SECONDS=2` give the short run |
| `verify-host-stop`    | Stop in the host ends the helper and a waiting question                                                 |

For support, copy the installer to `BeaconSupport-<token>.exe` and run it with `BEACON_SERVER=http://127.0.0.1:3011`.

A viewer and a host on the same desktop take the focus from each other. Test input with a second device or the virtual PC.

## Phone

- Build with `JAVA_HOME` set to Android Studio's `jbr`: `gradlew.bat :app:assembleDebug` in `apps/android-host`.
- The emulator reaches this computer at `http://10.0.2.2:<port>`; plain HTTP works in debug builds only. Its video needs a
  relay: start Coturn in Docker and give the fixture `DEV_TURN_URLS` and `DEV_TURN_SECRET`.
- Never install a debug build over the real app on a phone; removing the real app deletes its pairing. For a real phone, build
  a second app with `-PlabSuffix=.lab`, run `adb reverse tcp:3012 tcp:3012` and use `http://127.0.0.1:3012`.
- Always name the device with `adb -s`.

## Linux

- The app (`apps/linux-host`) needs Ubuntu 22.04 or newer with Rust, `libgtk-4-dev` and `nasm`, and an X11 desktop in a real login
  session: it reads the lock and the active person from logind. Without a screen, Xvfb on a login session does.
- `cargo test -p beacon-remote-linux -p beacon-remote-session`; the rest of the workspace is for Windows.
- `scripts/build-linux.sh` makes the package. Build it in the image of `scripts/linux-builder.Dockerfile`, so that it runs on older systems too.
- On WSL, take care that `DISPLAY` is not `:0`: that is the real screen of the PC.

## Checks

See [testing](testing.md). The backend tests need `TEST_DATABASE_URL` with a database that ends in `_test`, and run one file at
a time because they share it. `apps/web/test-browser/workspace.mjs` also checks 200 % page zoom with
`REMOTE_UI_ZOOM_REVIEW=1`.
