# 0082: A tunnel to a port, through the page's own connection

Status: accepted. The owner said yes on December 26, 2026 to a tunnel to a port on the computer or its network. This
replaces the earlier "no port tunnel" in [0001](0001-native-core-and-isolated-control-plane.md).

## Decision

1. **What it does.** While connected, the owner names a port on the computer (or on another device in its network). A port
   on the PC they sit at then leads there: the web page of a router, a database, Remote Desktop of another computer there. (Remote Desktop to the
   connected computer itself locks its desktop, and with it the tunnel.)
2. **The page's connection carries it.** There is no second connection, no new sign-in and no new key. The traffic runs in a
   lane of its own, `beacon-ports-v1`, inside the connection that the computer has already checked and approved
   ([0061](0061-peer-authentication-above-signaling.md), [0078](0078-approve-each-browser.md)). The server never sees it.
3. **Beacon Remote opens the port on the PC in front.** A web page cannot. The page opens a `beaconremote://tunnel` link; the
   installed app listens on `127.0.0.1` only, never on the network, and passes the bytes to the page through a WebSocket on
   `127.0.0.1`. Without the app (an iPhone, a borrowed PC) the page says that it needs it. **On Android since December 29, 2026** (roadmap U5): the phone app does the
   same by the same rules (`PortTunnel.kt`). A notification says which ports are open, with Close. "Open page" is the next section.
4. **Only the owner's own unattended connection has it,** as for the terminal ([0080](0080-a-terminal-on-the-owners-connection.md)):
   no guest and no support session. The desktop must be signed in and unlocked. While it is locked or sharing is paused,
   nothing new is opened and nothing passes.
5. **The computer connects as the signed-in owner,** with the rights of any program of theirs. The notice on the computer says
   that a tunnel is open. Its log notes that one was opened and closed, never where to or what passed.
6. **It ends with the connection,** with Stop, with the page, or when it is closed in the page. After a dropped connection the port
   stays open and is used again; the programs' connections through it end.

## "Open page" on Android

Chrome freezes a tab about one minute after another tab or app covers it, and a frozen page carries nothing. (Measured on Chrome 159 in a
virtual phone; Chrome 133 took five and a half.) So "Open page" does not open a second tab. The app shows the page itself, in a
window over the browser (`TunnelPageActivity.kt`). To Android the browser under it is still in view, so it keeps running.

- The link names only the local port and HTTP or HTTPS. Any website can make such a link; the app opens the window only for a port
  that is open at that moment, and nothing of the page goes back to whoever made the link.
- The window stays inside the tunnel: a link to any other address is not followed. It has no access to files or to the app.
- It asks for a username and password when the device does. It asks before it opens a page whose certificate cannot be
  checked, which is usual for routers, and remembers the answer only while the window is open.
- Every tunnel has the same address, `127.0.0.1`. So cookies and storage are deleted when the window opens and closes; otherwise one device's
  page would receive another's.
- It closes with the tunnel.

Limits: no downloads and no uploads in this window. Another app can use the port only while the Beacon page is in view, for example beside it in split screen.

## What keeps others out of it

- **Another website** could open the same kind of link. The app opens a port only after a page has connected to it with the
  one-time secret from the link, and only from the site of the Beacon server this app was built for or is paired with. The
  browser itself states which site a page belongs to; a page cannot change it.
- **The site's own content policy** now lets the page connect to `ws://127.0.0.1`, for this only. Everything else stays with
  the site itself.
- **Another device in the owner's network** cannot reach the port: it is on `127.0.0.1`.
- **Another program of the same Windows user** can use the open port, as with every such tunnel (`ssh -L` too). So can other
  Windows users signed in on that PC at the time, and any app on that phone. The page says so before the first tunnel.
- **A slow or endless transfer** cannot fill memory or hold up the picture: each connection has a window that the receiver
  opens again, at most 32 connections run at once, and the lane shares the relay as everything else does
  ([0079](0079-divide-the-relay.md)).

## Why it adds no new power

Whoever has this connection already controls the owner's desktop and has a terminal there. From it they could reach the same
ports. The tunnel only lets a program on this side use them.

## What it does not cover

- UDP. Remote Desktop, web pages, databases and file sharing work over TCP.
- The other direction: a port on the computer that leads back to this side.
- A tunnel without a page open, or on Android with the page out of view for more than about a minute.
