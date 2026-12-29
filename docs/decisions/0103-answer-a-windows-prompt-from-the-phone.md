# 0103: Answer a Windows prompt from the phone

Status: accepted. The owner decided on December 28, 2026: "the prompts should be acceptable from the phone. With a description
of what is being requested.. and make sure they are in sync and get cleaned up."

## Decision

- **The phone tells; the owner's own connection answers.** An alert says which computer, which program and which publisher.
  A tap opens that computer over the connection the owner already has ([0068](0068-one-continuous-console-connection.md)), where
  the prompt itself is shown and pressed. There is no second way to say yes, so none that a server or a stolen push could
  use, and what the owner presses is what Windows shows.
- **Same rule as that connection:** the owner only, unattended control on, and a browser approved at the computer
  ([0078](0078-approve-each-browser.md)). A new phone browser is approved once, there.
- **Nothing answers by itself.** No rules, no "always allow", nothing pressed before the tap.
- **Off until chosen,** for each phone, under "Alerts on this phone".
- **Left alone for eight seconds first,** so that a phone does not ring for a prompt someone at the computer is answering.
- **One alert for each prompt, everywhere the same.** The computer says that a prompt is up, repeats it every ten seconds and
  says when it is gone. The phone and the bell always show exactly those that are open: one that was answered, canceled or
  timed out goes from both, as does one on a computer that fell silent for 30 seconds or that the owner is connected to.
  Without a word from the server the phone takes an alert down after two minutes, when Windows has given up too.
- **An old alert opens nothing:** the page connects only while the prompt is still open, and otherwise says so.

## How the computer knows

The service looks for Windows' own prompt process, run by the system, on the unlocked desktop of the computer's owner. A helper
that lives a few seconds reads the prompt's text the way a screen reader does; it presses nothing. If the text cannot be
read the alert goes out without it.

## What others learn

The server keeps the computer, the program's name and the publisher line for a day, and that a prompt was up in the owner's
activity. A program's or a person's question is told the same way. Never a picture, a path or the answer. Google's push says only "ask the server" ([0091](0091-phone-push.md)); on a lock
screen the alert names neither the computer nor the program.

## Beacon's own question

Somebody else who asks to connect to a computer that asks first is told the same way, eight seconds after asking: their
address, and whether they want to see or also control. It goes once it is answered, withdrawn or two minutes old. The owner
presses Allow or Decline in the computer's own window, over their own connection.

## Questions of ordinary programs

The owner's app tells of a message box that came up after the last key or mouse movement and has waited for a minute. Any
input takes the alert down: somebody has seen it. Only windows with one to four buttons and nothing to type into or choose
from count, so that file dialogs, settings and installers stay quiet. The server learns the program's name and the window's
title, never what the box says; a title with a path stays on the computer. The report is signed with the computer's key and
has a purpose of its own.

## Not yet

Boxes that a program draws itself instead of using a Windows dialog, such as Explorer's "Replace or skip". A computer without
unattended control cannot be answered from afar.

## No picture in the alert

Decided December 29, 2026. Screen contents do not go into a push, and the server may not see them either. A tap shows the
prompt itself, live and in full, before anything can be pressed; a small copy sent ahead would say less and be older.

## Going back

Take the tick away on the phone's page, or turn off unattended access.
