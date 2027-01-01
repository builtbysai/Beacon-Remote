# 0075: Passkeys, Google and emailed links; the password as a fallback

Status: accepted by the owner on December 25, 2026. Built and tested; not deployed when this was written.

## Decision

- **Passkey.** Signs in alone, with no authenticator code: the device and its PIN, fingerprint or face are two steps. The
  browser must have checked the person. The site is `remote.builtbysai.com` only, not shared with Beacon View.
- **Google.** Authorization code with PKCE, asking only for the address. The identity is Google's subject, never the
  address. Accounts are not joined by address alone, as in Beacon View (its ADR 0027): the owner signs in and connects
  Google in Settings.
- **Emailed link.** Works once, for 15 minutes, one a minute for each address, and waits for a press because mail scanners
  open links. The answer never says whether an address has an account.
- **Password.** Optional. At least 8 characters, no composition rules, and refused when Have I Been Pwned knows it from a
  leak. Only five characters of its SHA-1 leave the server; if the service cannot be reached the password is accepted.
- A new address that Google or a link proves makes an account, within the same daily limit as sign-up.
- Two-step sign-in still asks for its code after a password, a link or Google.

## Safeguards

- An address someone typed first but never confirmed loses that password and those sessions when its owner proves it.
- Adding or removing a method needs a sign-in within the last ten minutes. So do export and deletion when the account has
  no password. A new method is announced by email.
- The last way to sign in cannot be removed.
- What a browser has started is held in memory for ten minutes, once, behind a cookie only it holds. A restart costs a
  second try. The callback from Google is not logged, because its address carries a one-use code.
- A passkey answer must carry its own account's handle, come from this page itself rather than another site's frame, and
  move its counter forward in one step, so two copies of one answer cannot both sign in (as in Beacon View).
- Instead of signing out and in, a browser can prove itself again with a passkey the account already has. It gets a new,
  just-signed-in session token, as a passkey sign-in would give it, and keeps its computers' approval; the authenticator
  code is still asked wherever it was.

## Since January 1, 2027

- Browsers that can offer passkeys in the address field do so on the sign-in card, with no button of their own; "Use a
  passkey" opens the browser's window for a security key. Other browsers keep the button.
- A passkey is named when it is made and can be renamed. Removing one asks once, in place.
- A passkey sign-in challenge is kept by the challenge itself rather than behind that cookie, so two open sign-in pages,
  or one page and a trip to Google, do not undo each other. Each still works once, for ten minutes.

## Settings

`GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`, together; without them the button is hidden. The redirect address is
`<WEB_ORIGIN>/api/auth/google/callback`. Emailed links use the existing `RESEND_API_KEY` and `MAIL_FROM`.

Remote uses **its own Google Cloud project**, not only its own client in Beacon View's. The name, logo and publishing
status on Google's consent page belong to the project, and View's project also asks for Drive access. Remote already has its
own sending address on the shared mail domain.

## Not covered

Existing sessions are not ended when a method is removed ("End other browser sessions" does that). Tested with Chrome's virtual authenticator and a stand-in for Google, not
yet with a real phone or Google itself.
