# 0074: Setup in one go

Status: accepted December 25, 2026, at the owner's request ("fix all the friction").

## Before

About fourteen steps: two administrator prompts, three installer boxes, a code made in the browser and typed into the
host, and unattended access behind a tab with two buttons that looked alike. The installer was 59.5 MB because the
programs were stored uncompressed, and twice.

## Decision

1. **The installer asks one question.** Then it opens the host with `--first-run`. It asks for no administrator
   approval.
2. **The browser adds the computer.** The host starts a device-pairing request (the flow phones already used), opens
   the website at `#pair=XXXX-XXXX` and waits. The signed-in person sees the computer's name and code and selects Add.
   A code from the workspace still works, under **Use a pairing code**.
3. **Unattended access is the next page, with one button.** It stays an explicit choice made on the computer. One
   administrator approval installs both services and trusts the certificate (ADR 0035); the page says so before the
   button is pressed. Declining leaves access after Windows sign-in on.
4. **The programs are compressed in the installer**, with a checksum checked when they are unpacked.

## Why this is safe enough

- The request holds a name and a public key for ten minutes, and the private key never leaves the computer. Approving
  needs a signed-in session, the same origin and a press of Add. The code is in the address's fragment, so it reaches
  no server log.
- The risk of any flow like this is a link sent by someone else: approving it adds _their_ computer to your account. It
  gives them no access to your account or to your other computers. The page shows the code and says to add it only if
  the computer in front of you shows the same one.
- The page to open is built from the server the host was told to use, never from the server's answer.
- The browser keeps the code for ten minutes, so signing up and confirming the address does not lose it.

## Not done

A certificate from a public authority: the owner chose to keep the self-signed one, so Windows can still warn about an
unknown publisher when the installer is first opened.
