# 0109: Connections from the computer's own network only

Status: accepted December 29, 2026. Built; needs a real home network.

## Problem

Some computers should be reachable at home and nowhere else. Turning remote access off is the only way to say that today, and a
setting kept on the server would go with a stolen account.

## Decision

- The app on the computer has "Connections from this network only", off by default. It can be changed only there.
- The computer keeps the rule. It uses no relay and asks no server for its public address, listens on its private addresses only, and
  drops every address of the viewer that is not a private one: 10/8, 172.16/12, 192.168/16, link-local, and the same for IPv6.
- The rule holds for ordinary sessions, support, the sign-in service with everything that runs over it, and the separate network process.
- Where the sign-in service is installed the setting lies beside its program, readable by all and changeable by an administrator, so
  Windows asks both ways. Otherwise it is the Windows user's own. Either one is enough to limit the computer, and if the service cannot
  read it, it counts as set.
- Setting up the sign-in service later takes the setting along before anybody can connect to it.
- The computer reports it, and the owner sees it on the site: under the computer's access, and after a few seconds in a connection that
  does not come up. The report allows nothing; it is only shown.

## What it does not mean

- Signing in, and finding each other, still go through the server. Without the internet nobody connects.
- A network joined by VPN counts as the same network if it uses private addresses.
- It limits new connections. One that is open when the setting changes stays until it ends; Stop ends it at once.
- A browser hides its local address behind a random name, which Windows looks up on the network. A router that keeps devices apart
  ("guest network", "client isolation") prevents that, and then there is no connection.

## Checked on the virtual PC, December 29, 2026

- Set from the menu, Windows asked, the mark appeared and the site knew within a heartbeat.
- With it, the owner's connection and one that asks first both came up from the same network; the computer offered its private address
  and nothing else.
- Told the viewer's address was one seen from outside, the computer sent it nothing. Without the setting it sent eight packets to the
  same address, and with the setting it did so again once the address was given as a local one.

## Not done

Phones as the computer being reached, naming particular networks, and telling people other than the owner about the setting.
