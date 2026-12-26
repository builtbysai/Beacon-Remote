# Architecture brief

A one-page summary, written December 25, 2026 at release `078c5ae7`. The code and the linked documents win where they
differ; some older pages still describe finished work as planned.

**Parts**

- **Windows app** (Rust, installed per user): the host window (all questions and settings), the agent (identity,
  polling, sessions) and the session helper (capture, H.264, input).
- **Windows services**, only with unattended access: one reports the computer online before sign-in; the sign-in service
  starts a worker in the console session that shows the lock screen, administrator prompts and the desktop.
- **Installer**: one signed program (self-signed certificate). It also runs temporary support without installing.
- **Web app** (React): account, computers and viewer. **Backend** (Fastify, PostgreSQL): accounts, pairing, permissions,
  signaling. **Coturn**: relay. **Android host**: a phone can be viewed and controlled.

**A connection**

1. The backend checks the account and issues a short lease; only one person controls at a time.
2. Offer and answer pass through the backend. The computer signs its WebRTC fingerprint through a chain that starts at
   its own key; the browser remembers that key and refuses an unattended computer that cannot prove itself.
3. WebRTC connects directly if it can, else through the relay. Media is encrypted end to end, also on the relay.
4. In Chrome and Edge the page decodes H.264 itself, skipping the jitter buffer; small frames also take a faster data
   channel. Input, clipboard, files, camera and printing use data channels.

**Accounts**

Email and password only: at least 12 characters at sign-up, 16 with an operator's invitation. Email links verify the
address and reset passwords; they do not sign you in later. Two-step sign-in with an authenticator app is optional. There
is no Google sign-in and there are no passkeys. A computer is added by approving its short code on the website.

**Unattended access**

Off until the owner turns it on, with one administrator approval. The sharing notice with Stop always shows. Attended
sessions ask the person there.

**Deployment**

One Oracle server, Docker Compose, behind the Caddy that Beacon View owns; Remote has its own database. Pull requests need
four checks. Back up, deploy website and server, then publish the signed installer and update feed.

**Known gaps**

- The computer trusts the server about who the viewer is.
- No physical computer has been accepted on this release; latency is 71 ms on the test VM, the goal is 25 ms.
- Self-signed: Windows warns on first download.

**Read next**

[security](security.md), [unattended access](unattended-access.md), [sign-in authority](signin-authority.md),
[deployment](deployment.md), [roadmap](roadmap.md); ADRs [0038](decisions/0038-temporary-support.md) support,
[0048](decisions/0048-boot-login-and-restart.md) sign-in screen, [0061](decisions/0061-peer-authentication-above-signaling.md)
identity, [0068](decisions/0068-one-continuous-console-connection.md) one connection,
[0071](decisions/0071-latency-budget-and-direct-video.md) latency, [0074](decisions/0074-setup-in-one-go.md) setup.
