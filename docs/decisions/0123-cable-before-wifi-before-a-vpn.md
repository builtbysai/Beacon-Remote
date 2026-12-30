# 0123: Cable before Wi-Fi before a VPN

Status: built December 30, 2026.

## Problem

Two computers can often reach each other in several ways: a cable, Wi-Fi, a private network such as Tailscale, the relay. The first pair of addresses that answers is
kept for the whole connection; the library offers no later change. A browser that names all its addresses (one that may use the camera or microphone) tries a private
network first. On the lab laptop, with a cable and Wi-Fi beside it, 10 of 10 connections went through the private network at about 25 ms instead of 1 to 6 ms. A browser that
names only its main address was not affected: 12 of 12 on the local network.

## Decision

- **The computer ranks the addresses**, its own and the viewer's: cable, Wi-Fi, another network, private network. It looks up its adapters once for each connection. An
  address of the viewer counts as the adapter whose network it is in. `100.64.0.0/10` always counts as a private network.
- **Its own ranks stay below those of a browser.** A pair counts by the lower of its two, so this order decides.
- **An address of a private network waits**: 150 ms, and 1.5 seconds if the viewer also has an address on a cable or Wi-Fi network of this computer. If nothing else answers by
  then, it is used.
- **Only a device's own UDP address is ranked.** What a router or the relay stands for keeps its place behind those.
- **Up to 64 addresses may wait** on the page, the computer and the server, 16 before. A computer with many adapters sends more than 16 at once, and a busy server then closed the
  connection: "Could not reach the computer".
- **The log names the kind of way, never the address.**

The same rules hold for the desktop, sharing with Allow, and copies between two computers, on Windows and Linux.

## Not done

- Changing the way during a connection, for example when a cable is plugged in: reconnecting does it.
- Telling cable from Wi-Fi where both are in one network: either may be taken.
