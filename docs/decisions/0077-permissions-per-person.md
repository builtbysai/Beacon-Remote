# 0077: Permissions per person

Status: accepted. The owner asked on December 25, 2026 for roles, and overnight for the [checklist](../rustdesk-gap.md) to
be worked through; this is its first item.

## Decision

For each person, on the team ([0037](0037-teams.md)) or on one computer ([0024](0024-remembered-support-relationships.md)), the owner
chooses which tools they may use: files, shared folder, clipboard, device sound, recording, printing and screen structure.
Viewing or controlling stays the person's role.

- **It is a ceiling, not a permission.** The computer still asks, or follows its own settings, for each tool. What the owner withholds
  is not offered to them and cannot be allowed there.
- **The computer enforces it.** The limit travels with the connection. A withheld tool gets no channel, so settings on
  the computer that need no question, such as the automatic clipboard, do not open it either. An unknown name allows
  nothing.
- **A computer that cannot enforce it gets no limited connection.** Computers say in their presence report that they
  can. An older installation or a phone does not, and the request is refused with the reason.
- **No limit is the default,** so existing access is unchanged.
- **Changing a limit ends that person's open connections,** as changing their role does.

A one-time support code carries no limit: it is for a person the owner has not named, and each tool is asked for.

## Not in this decision

Administrator prompts for other people. They are shown only by the sign-in worker, which runs as SYSTEM and which other
people never connect to ([0076](0076-several-people-on-one-computer.md)). Opening it to them needs its own decision.
