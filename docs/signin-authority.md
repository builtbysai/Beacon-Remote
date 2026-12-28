# The Windows sign-in service

How a trusted computer can be reached at its lock screen, and what keeps that safe. The decisions are
[0048](decisions/0048-boot-login-and-restart.md), [0063](decisions/0063-system-session-attach-threat-model.md) and
[0068](decisions/0068-one-continuous-console-connection.md). It is live, needs unattended access with an administrator's
approval, and is built with the Cargo feature `signin-media`; the server needs `SIGNIN_AUTHORITY_ENABLED=true` and
`SIGNIN_MEDIA_ENABLED=true`.

## Who holds what

| Part                         | Runs as                            | Key                                | May                                                   |
| ---------------------------- | ---------------------------------- | ---------------------------------- | ----------------------------------------------------- |
| Supervisor (Windows service) | SYSTEM, session 0                  | Its own Ed25519 key, machine DPAPI | Start and stop its worker, ask the server for a lease |
| Worker                       | Restricted SYSTEM, console session | New key at every start, in memory  | Capture and input while a lease lives                 |
| Session program              | The signed-in owner                | None of the above                  | Files, clipboard and tools on the owner's desktop     |
| Boot service                 | SYSTEM                             | A third key, presence only         | Say that the computer is on                           |

No key can stand in for another: each has its own signing domain, and the server refuses a key registered for a second
purpose. Private keys are never copied between processes.

## Installing

- The owner must have turned on control for their own account locally. Then one administrator approval installs the service,
  registers its public key and trusts Beacon's certificate.
- Program Files holds the programs, in a folder per version that ordinary users cannot write, with a manifest of hashes.
  ProgramData holds the key, readable only by SYSTEM and Administrators. Files with unexpected permissions, links or
  contents are refused, never replaced.
- Repair keeps a local Disable and the registered key. Removal deletes only what the service made, and puts the
  Ctrl+Alt+Del policy back if it still holds Beacon's value.

## Starting the worker

The supervisor duplicates only its own token, removes privileges and starts its own verified program on `winsta0\Winlogon`
in the active console session, inside a job that ends it with the service and forbids child programs. They talk over a
single-use local pipe that only SYSTEM can open; each side checks the other's process, session and token. The pipe has
fixed, bounded messages: no commands, paths, passwords or pictures.

The console counts when it is locked or when nobody is signed in. The owner's desktop follows on the same connection; another
person's desktop is never shown and ends the connection with "Someone else signed in".

## Leases

- Only the owner's own browser session can take one, with the current standing policy, and nobody else can renew it.
- A lease lasts at most 15 seconds and is renewed. Its end is counted from before the request, on a clock that includes
  sleep, so a delayed answer never lengthens it.
- The absolute limit is five minutes at the sign-in screen, longer once the computer reports its owner's desktop.
- Sign-out, a lowered policy, Stop, a new worker, another console or a server restart end it. An ended lease cannot be
  renewed.
- At the sign-in screen the worker offers picture and input only. Files, clipboard and the other tools need the owner's
  desktop.

Requests from the computer carry a timestamp, a one-time nonce and a signature:

| Route                                                   | From the                 | Purpose                                       |
| ------------------------------------------------------- | ------------------------ | --------------------------------------------- |
| `POST /api/agent/signin-binding`                        | Signed-in owner's app    | Register or remove the service's key          |
| `POST /api/signin/heartbeat`                            | Supervisor               | Say what the console shows and whether ready  |
| `POST /api/signin/pending`, `/api/signin/authorize`     | Supervisor               | Find a lease, then check it                   |
| `POST /api/signin/wake`                                 | Supervisor               | Ask once a second whether to raise the prompt |
| `POST /api/signin/disable`                              | Supervisor               | Pass on a local Disable; can only lower       |
| `POST /api/machines/:id/signin-leases`                  | Owner's browser          | Take a lease                                  |
| `POST /api/signin/leases/:id/{renew,stop}`              | The same browser         | Keep or end it                                |
| `GET /api/signin/leases/:id/signal?role=viewer\|worker` | That browser, the worker | Offer, answer and candidates                  |

The signaling route takes one connection per role, refuses unknown fields and binary frames, and checks the lease with every
message. Nothing it carries is logged.

## Raising the password prompt

The lock-screen picture is on the user's desktop; the password prompt is on Winlogon. Windows ignores injected keys on the
picture, so when the owner connects to a locked computer:

1. The server keeps the request for 30 seconds; the supervisor asks for it with a signed question and gets yes or no.
2. While the console is still locked, the supervisor sends Ctrl+Alt+Del through Windows' own `SendSAS`.
3. A short-lived helper checks that the prompt came. If the picture still has the input it presses Ctrl, at most four times.
   It never types and never runs on an unlocked desktop. Its exit code `0x57SSEEEE` names the step and the Windows error.

The viewer's own Ctrl+Alt+Del takes the same path, at most once per press and within five seconds.

`SendSAS` needs the Windows policy `SoftwareSASGeneration` to allow services. The administrator-approved setup sets that and
keeps the old value in `%ProgramData%\BeaconRemoteSignIn\sas-policy.previous`. Only the service in session 0 calls it, as itself:
Windows silently ignores the call from a restricted token.

## Turning it off

- **Off at the computer** needs no network and no administrator. It deletes `enabled.marker`, which users can delete but not
  create, and tells the service, which ends the worker and writes `disabled.latch`. Either one stops a worker from starting.
- A failed save is shown as not confirmed; access stays off in memory and the save is tried again.
- Turning it on again needs the administrator-approved setup.
- **Off from the website** works at once on the server, and only lowers.

## Looking into a problem

The worker cannot write the normal logs. A small log in the protected ProgramData folder holds states and errors only: what the
console reported, the worker's steps, why it stopped. It never holds keys, grants, pictures or input. The worker's exit code
names the step that failed.
