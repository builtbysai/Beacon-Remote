# 0078: The computer approves each browser

Status: accepted. The owner said yes on December 26, 2026 to a one-time approval of each new browser or phone. This is step 4 of
[0061](0061-peer-authentication-above-signaling.md) for the owner's unattended connections.

## The gap

A computer proves itself to the browser, but takes the server's word for who the browser is. Someone who controls the
server, or who signs in with a stolen account, can open an unattended connection. A terminal and a port tunnel would make
that worse, so this comes first.

## Decision

1. **Each browser has its own key.** Ed25519, made in the browser, not exportable, kept in that browser.
2. **The computer keeps the list of approved browsers,** in the sign-in service's protected folder. The server can take a
   browser off the list. It can never add one.
3. **The first browser is approved at setup,** with the administrator approval setup already asks for.
4. **Every later browser is approved once,** either from a browser that is already approved, which signs the new
   browser's key for each computer, or on the computer itself with an administrator approval. Both screens show the same
   code, made from the new browser's key, to compare.
5. **The browser signs its answer.** The statement names the lease, the browser's own DTLS fingerprint and the nonce from the
   computer's offer. The worker checks it before it accepts the answer: no approved key, no connection, no input and no
   picture.
6. **Removing a browser is remembered,** so an old approval cannot bring it back. An approval names the computer by the
   sign-in service's key, which is new after every fresh setup, so approvals from before it count for nothing.

## What it does not cover

- **The website's own code.** A server under someone else's control can also send changed code to a browser that is already
  approved, and use its key while the page is open. The key cannot be copied out, and a browser that never opens the site
  cannot be used. Closing this needs an installed viewer.
- **Guests and support sessions.** A person at the computer approves those, as today.
- **The network broker** ([0069](0069-signin-network-broker.md), off).
  It gets no list, so it refuses every browser. The worker has to check the answer itself before the broker is turned on.
- **A lost list.** Clearing the browser's data loses its key: that browser is new again. With no approved browser left, the
  approval is done at the computer.

## Order of work

1. The signed approval, the same in TypeScript and Rust, with a shared test vector.
2. The server: browsers and requests, relaying proofs and approvals, removal.
3. The website: the browser's key, asking, approving, the list with Remove.
4. The sign-in service and worker: the list, the check, setup and local approval.
5. On the VM: an approved browser connects; a new one is refused, approved and then connects; a removed one is refused, also
   with its old approval; a server that vouches for a browser by itself is refused.

Nothing is required until all of it is in place. Production has no computers, so there is no change-over period: from
that release on, a computer always checks.
