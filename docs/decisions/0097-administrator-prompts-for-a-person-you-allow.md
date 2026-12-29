# 0097: Administrator prompts for a person you allow

Status: accepted by the owner on December 28, 2026, with the limits below. In work and off
(`PERSON_ADMINISTRATOR_ENABLED`). It stays off until the security review of the sign-in worker.

## Today

Another person never sees a Windows administrator prompt, the lock screen or the sign-in screen. Their session pauses, says
that Windows is asking, and goes on once someone at the computer has answered
([0096](0096-a-windows-prompt-pauses-a-session.md)). The owner's own unattended connection shows and answers them.

## What it would take

Prompts are drawn on a desktop only the sign-in worker may see, and it runs as SYSTEM. A helper in the person's session
cannot pass the picture or the answer on; anything that made it possible would be a way around Windows' own protection. So
a person with full access would have to use the owner's kind of connection.

That is everything the owner can do on that computer: the lock screen, signing in and out, the terminal, a tunnel, and every
program with administrator rights. "Files and administrator prompts" ([0076](0076-several-people-on-one-computer.md)) says
less than it is.

## Proposed

1. **Off for everyone.** The owner turns it on for one person on one computer, on the website, after proving it is them.
2. **The computer agrees too.** That person's browser is approved at the computer with an administrator prompt
   ([0078](0078-approve-each-browser.md)), never by another browser and never by the server.
3. **They cannot pass it on.** The computer marks their browser as one that approves no others. Today every approved browser
   may approve the next, so this mark comes first.
4. **One at a time.** The owner's Connect takes over. Either may be stopped at the computer.
5. **It is always said:** their address on the notice on the screen, every connection in the owner's activity, and an alert
   to the owner's phone.
6. **Taking it away** ends their connection at once and removes the browser from the computer's list, for good.
7. **Not before the security review** of the sign-in worker, which [the roadmap](../roadmap.md) already asks for.

## Instead, for now

The person at the computer answers the prompt. If nobody is there, the owner connects and answers it.

## Built so far

- The owner's choice for one person on one computer, after a sign-in within ten minutes. Not for a team, not for a person with
  fewer tools, and gone when the access is shared again, runs out or is taken away.
- The computer asks for that person's browser with its code and an administrator prompt, and marks it `.person`. Such a browser
  approves nobody and never becomes one of the owner's.
- The computer reports these browsers every ten seconds and drops those the owner no longer allows. Only an approval at the
  computer brings one back; the browser's key itself is not blocked, because the person uses it for their own computers.

**Nobody connects this way yet.** The sign-in worker is not told about these browsers, and the server makes no connection for
them. Still to build: their connection, one at a time with the owner first, their address on the screen's notice, the activity
and the alert.
