# 0113: SSH to another device, with the computer's own client

Status: accepted. The owner ordered SSH in the page on December 29, 2026 (free items only). It changes the plan in
[the research](../research/p2-options.md), which wanted an SSH client inside the page.

## Decision

- The terminal ([0080](0080-a-terminal-on-the-owners-connection.md)) has a button "SSH". It asks for user, device and port, and types
  `ssh -p 22 user@device` into the shell. Windows' own OpenSSH client does the rest. It works on a phone too.
- The last five devices of each computer are kept in this browser: user, address and port. Never a password or a key.
- Only letters, digits and `. _ - :` get into the command, and nothing that begins like an option. What was stored is checked again.

## Why not a client in the page

- A client in the page would need its own encryption, its own list of known devices and a place for keys. OpenSSH has all three, is
  kept up to date by Windows, and the keys and `known_hosts` stay on the computer.
- No ready and maintained SSH client for a web page was found.
- The computer sees what passes. It would not with a client in the page. It is the owner's own computer, and whoever has this connection controls it
  already.

## What it does not cover

- A computer without the OpenSSH client says that `ssh` is not known. Windows 10 and 11 come with it; it can be removed.
- If a program runs in the terminal, the command goes to that program. The person sees it.
- Phones as the computer being reached: they have no terminal.
