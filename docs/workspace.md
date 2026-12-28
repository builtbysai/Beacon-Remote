# Working on Beacon Remote

The entry point for every contributor and coding agent. The [roadmap](roadmap.md) says what is next, [features](features.md)
what exists, [local development](local-development.md) how to run it, [testing](testing.md) how to check it and
[deployment](deployment.md) what is live.

## Rules

- Start each change on a new branch from `origin/main`. Publishing source is not a release, and a green build is not proof on
  a device.
- Beacon Remote, Beacon View and Motive are independent. Never change View's checkout, worktrees, processes or databases
  for Remote. The Oracle server's Caddy is shared: check both products after touching it.
- Never stop an unknown program to free a port. Never delete volumes, follow directory junctions in a cleanup, or use a
  production database for a test.
- Development, dependencies, caches and temporary files belong on D:.

## The shared workstation

| What                        | Where                                                                                                |
| --------------------------- | ---------------------------------------------------------------------------------------------------- |
| Checkout                    | `D:/Dev/Beacon-Remote`                                                                               |
| Secrets and test identities | `D:/Beacon-Secrets`, outside every repository; only the owner, SYSTEM and Administrators can read it |
| Encrypted backup            | `C:/Users/Saiha/Beacon-Backups`; its password is in the secrets folder                               |

Dot-source `. ./scripts/Enter-Workspace.ps1` first. It sets paths and the local database address, and shows no values. If the
folder is elsewhere, pass `-PrivateRoot` or set `BEACON_PRIVATE_DIR`. When a key is missing, stop: never use a blank or a new
one instead.

Inside the secrets folder:

| Folder              | Holds                                                                              |
| ------------------- | ---------------------------------------------------------------------------------- |
| `remote/local`      | The development database password, test accounts and the state of the local server |
| `remote/production` | Recovery copies of the server's settings. Never defaults for a test                |
| `remote/acceptance` | The paused Android test. Its `STOP` file stays                                     |
| `remote/signing`    | The keys for updates, Android, Windows and signed removal                          |

`README.md`, `CREDENTIALS.csv` and `ROTATION.md` there explain what each credential is for and how to replace it. Never commit
anything from it, and never print a rendered Compose file or a container's environment.

- An identity protected by Windows (DPAPI) works only for its Windows user on its computer. Moving the file does not move it.
- Never run `make-update-key.mjs` over an existing key: installed apps accept only the pinned one.
- Back up before moving or deleting, and try the backup. GitHub holds the source, not secrets or databases.
