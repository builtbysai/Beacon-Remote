# 0084: Emails that say what changed

Status: accepted. The owner chose the design "The Statement" on December 27, 2026, from three directions.

## Decision

- **One layout** (`statement-mail.ts`, and the same in `render-alert.py` for the server): the product's logo and name, one
  large sentence on a tinted block, one action, and the details below. Every email has a text version with the same facts
  and links. The logo is one file for everybody, so opening an email tells the server nothing about who opened it.
- **Security emails name the change, the browser and the time.** The time is in the zone the browser reports, always
  written out, and UTC when it is not known. No place is given: the service does not look one up and will not guess.
- **New emails:** password changed, passkey or Google added or removed, two-step sign-in on or off, wrong codes after a
  right password, a browser approved for computers. These always go out. A computer added or removed and access given to
  a person can be switched off in Settings.
- **"This wasn't me"** opens `#notice=<id>`. The id is no key: the page asks for sign-in, shows the change only to its own
  account, and does nothing until a button is pressed. It offers signing out the other browsers, removing ways to sign
  in, approved browsers and people, two-step sign-in, and a link for a new password.
- **The change never waits for the email** and never fails because of it. A failed email is logged without its content.
- **One incident for the server.** Checks that fail together make one email; another when a further check joins, one a day
  while it lasts, and one when everything passes again. An unsent email is tried again on the next run.

`account_notices` keeps what was said for a year. Both the browser and its zone are what the browser says about itself:
shown, never trusted.

## Not covered

Someone who took over an account and turned on two-step sign-in locks its owner out; only the operator can undo that.
Server emails have no button, because no page shows the server's health.
