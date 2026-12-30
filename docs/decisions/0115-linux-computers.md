# 0115: Linux computers, X11 first

Status: accepted. The owner ordered it on December 29, 2026 (free items only). It carries out the X11 part of
[0066](0066-hosting-beyond-windows-and-android.md); Wayland, Raspberry Pi and macOS stay as described there.

## Decision

- One app for Linux desktops that run X11, as a `.deb` for Ubuntu 22.04, Debian 12 and newer. It is a GTK window over the same
  presence loop, session code and protocol as on Windows. Fedora and Raspberry Pi are not built.
- **Somebody at the computer allows each connection.** There is no access without asking, no sign-in screen, no terminal and no tunnel. The
  computer tells the server that it runs Linux, so the website does not offer what it cannot do.
- A session has the screen, mouse and keyboard, Copy text, and with their own check mark files and recording. Sharing shows a window with
  Pause and Stop, and a notification with Stop. If the window program dies, sharing ends with it.
- **A shared folder is chosen for each session.** The question for it has "Choose a folder" in place of Allow. It can only be read. A name that is not there leaves the
  question open, and the chooser closes with its question. The chooser is always the app's own window, never one of the desktop's: the remote person's clicks
  are refused only on Beacon's own windows.
- A locked desktop, or another person's desktop in front, ends the session and refuses new requests without asking.
- On Wayland the app says that it needs an X11 or Xorg desktop and does nothing else.
- The picture is H.264 from OpenH264, compiled from its source. No hardware encoder yet.
- Removing the computer on the website makes the app delete its key and confirm it. The program belongs to the package system and stays.
- Uninstalling the package leaves the key in the person's home folder, as is usual on Linux; removing the computer on the website first deletes it.
- An update is a new package. The app checks the signed release list once a day and offers the download page; it installs nothing.

## Limits

- **X11 does not separate programs.** Any program of the same person can read the screen and press Beacon's buttons, Allow as well. Beacon refuses
  the remote person's clicks and keys on its own window; it cannot refuse those of another local program.
- The key is a file that only this person can read, not a protected store as on Windows. Who copies the home folder copies the key.
- Beacon learns of the lock from the desktop session (`LockedHint`). A screen locker that does not report it, such as a bare `xlock`, is not
  noticed: the session goes on and shows the locker.
- The person who builds OpenH264 from source is not covered by Cisco's patent licence; that covers only Cisco's own binary. For the owner's
  own use this costs nothing. Before the app is offered to the public, this needs a decision.
- The package is not signed by itself. Its hash is in the signed release list and on the download page.
