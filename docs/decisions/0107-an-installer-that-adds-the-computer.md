# 0107: An installer that adds the computer

Status: accepted December 29, 2026. Adds to [0074](0074-setup-in-one-go.md) and [0088](0088-one-address-for-a-new-device.md).

## Before

On a new PC the address with the code led to two steps: install the app, come back to the page, press Add this PC.

## Decision

- The page gives the installer the code in its file name: `BeaconRemoteSetup-AB3K-9PQ2.exe`. The file itself is the same signed
  release, so its signature and checksum do not change.
- The installer asks one question that names the code: "This computer joins the account that made the code AB3K-9PQ2." After
  **Install and add** the app joins with that code, with no browser and nothing to type.
- A renamed file, a used or old code, or an update of a computer that is already added: the code is not used, or the app says that it
  did not work and offers the usual ways.
- The app takes the code from the installer through its environment, not as an argument. A `beaconremote:` link is an
  argument, and a web page must not be able to add a computer without a press.

## Why this is safe enough

- The code is the one of 0088: 15 minutes, once, ended when the panel is closed. An installer found later adds nothing.
- Who has the file within that time can add **their** computer to the account. That gives them no access to anything in it, and
  the owner gets an email about each added device and can remove it.
- Somebody else's file would add your computer to **their** account. That is what the question says, and access without
  asking stays a separate choice made on the computer.

## Add to my account, without a code

This existed: an app that is not added yet opens the browser, and the signed-in page asks to add that computer by name (0074).
