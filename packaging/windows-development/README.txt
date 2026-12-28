Beacon Remote for Windows: update package

This package updates Beacon Remote and is used by its own updater. To install
Beacon Remote, use the installer from the Downloads page instead.

Installing by hand: extract this archive into a folder you own and run
Install.ps1. It installs for this Windows user only and needs no administrator.
Uninstall.ps1 removes the programs; with -ForgetIdentity it also removes this
computer's pairing. Remove the computer on the website too.

The update is signed by the Beacon Remote update key, which the app checks.
Windows may warn, because the certificate is Beacon's own. The previous version
is kept in the "previous" folder next to the program.
