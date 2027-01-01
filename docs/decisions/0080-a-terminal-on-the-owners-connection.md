# 0080: A terminal on the owner's connection

Status: accepted. The owner said yes on December 26, 2026 to "a terminal without the desktop". This replaces the earlier
"no terminal" in [0001](0001-native-core-and-isolated-control-plane.md). It came after the one-time approval of each
browser ([0078](0078-approve-each-browser.md)), as agreed.

## Decision

1. **Only the owner's own unattended connection has it.** Guests and support sessions do not, whatever they may control.
   The computer enforces this: only that connection reaches the program that opens a terminal.
2. **It is an ordinary Windows PowerShell window without the window.** It runs as the signed-in owner, with the rights of
   any program they start: never as SYSTEM and never as administrator. `cmd`, `pwsh`, `wsl` or `ssh` can be started in it.
3. **The desktop must be signed in and unlocked,** as for every other tool. While it is locked or sharing is paused, nothing
   typed arrives and no output leaves; it goes on after unlocking. The connection already shows the sign-in screen, so
   signing in comes first.
4. **It opens only when the person asks,** on a channel of its own, `beacon-terminal-v1`. The notice on the computer says that a
   terminal is open.
5. **Without the desktop.** "Terminal" on the computer's page connects and shows the terminal instead of the picture. While
   the picture is hidden the computer sends one picture a second instead of up to 60, and at most 100 kbit/s of them,
   from the first one on (December 28, 2026). Measured against a virtual computer with 300 ms of delay: at 256 kbit/s a
   terminal had not opened after 50 seconds, and now opens in 19 to 35 and answers in 0.7; at 1 Mbit/s with 5 % loss it
   had not opened either, and now does in 18 to 31. At 128 kbit/s with 2 % loss it still does not open within 45 seconds. Shown again, the picture is sharp at once.
6. **Output waits for the reader.** The page confirms what it has shown, and at most 256 KB are under way. A program that
   prints without end cannot fill the connection, and Ctrl+C works at once.
7. **It ends with the connection,** like closing a terminal window: the shell and its console programs stop. Programs with a
   window of their own go on. This stays the default. The exception is item 9.
8. **Nothing typed or shown is recorded** by the computer's logs, the server or the page. The log on the computer notes only
   that a terminal was opened and closed.
9. **Let it finish** (January 1, 2027, owner's go-ahead on December 30, 2026). Only where the owner has allowed it for this computer
   on its page, a terminal can be opened with **Let it finish**. If its connection ends, the shell takes no more input and runs
   on only until its command ends or its time limit passes: 30 minutes unless chosen otherwise, 2 hours at most. Then the
   shell and everything it started are ended together.
   - While it runs alone, the computer says so: its app shows "A terminal is finishing" with the time left and a Stop
     button, and the computer's page on the web says the same, with Stop.
   - Its output stays on the computer, in memory, the last 256 KB of it. It never goes to the server. Opening the
     terminal again on a new connection within the time reattaches it and shows what was kept; only the owner's own
     connection has a terminal (item 1), so no one else can.
   - The owner hears how it ended through the usual alerts: finished (with its exit code), time limit reached or stopped.
     The alert says which computer and how, never what ran.
   - It ends at once when the owner presses Stop (on the computer or the web), chooses Go offline, removes the browser
     that opened it, signs that browser out, turns the permission off, or when the computer's access no longer allows the
     owner's unattended connection. The computer asks the server every 15 seconds whether it may go on. When the server
     cannot be reached it runs on to its limit, since nothing can be typed into it meanwhile.

## Why it adds no new power

Whoever has this connection already controls the owner's desktop and could open PowerShell there. The terminal reaches the
same account with the same rights; it is only quicker, and works on a slow connection or a phone.

## What it does not cover

- **Work that must outlive the connection by more than 2 hours.** Use a scheduled task or `Start-Process`.
- **Administrator work.** Windows' own prompt appears on the desktop, where the owner can answer it.
- **A computer where nobody is signed in.** There is no terminal at the sign-in screen.

## The page

The terminal is drawn by xterm.js (MIT). The site's content policy forbids styles made by scripts and stays as it is, so the
page hands xterm's styles to the browser as a constructed style sheet instead.
