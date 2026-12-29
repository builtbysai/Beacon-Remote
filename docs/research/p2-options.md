# The P2 items: what each takes and costs

Status: research, December 29, 2026. Nothing here is built, bought or signed up for. Prices are from that day and in US dollars.
Effort as in the [roadmap](../roadmap.md): S up to a day, M a few days, L more. "Not checked" means that no reliable source was read.

## In short

| Item                               | Recommendation                                                 | Effort     | Money                                           |
| ---------------------------------- | -------------------------------------------------------------- | ---------- | ----------------------------------------------- |
| SSH, VNC, RDP                      | Yes, SSH first: in the page, over the tunnel. No gateway       | M, M, L    | None                                            |
| Recovery below Windows             | A KVM device by its own page through the tunnel. AMT as a test | S; L       | $40 to $385 for a device, once; AMT none        |
| Mac and Linux computers            | Linux first. Mac only if a Mac is there to test with           | L each     | Linux none; Mac $99 a year to give it to others |
| iPhone and iPad                    | Keep the website. No app                                       | S to check | None; an app is $99 a year                      |
| Self-hosting                       | Broken until today, repaired. Prove it once on a clean server  | M          | None on own hardware                            |
| Troubleshooting helper             | Yes, fixed rules, no AI                                        | M          | None                                            |
| USB, smart cards                   | No. Files, printing, camera and clipboard cover most of it     | L          | A certificate, near $1,000 a year               |
| Virtual display (P1 9)             | Try the existing signed driver on the virtual PC               | M to try   | None to try                                     |
| A publicly trusted app certificate | The best value for money here, if installing should not warn   | S          | About $10 a month                               |

## SSH, VNC and RDP

The roadmap feared a gateway that sees the session. It is not needed. The tunnel ([0082](../decisions/0082-a-tunnel-to-a-port.md)) already
carries any TCP port through the page's own encrypted connection. Today it ends in the Windows app on the viewer's side, for programs there. If it
ended in the page instead, a client inside the page could use it, also on a phone, and the server would still see nothing.

- **SSH:** a terminal is there already; what is missing is an SSH client in the page and safe handling of keys and of the other computer's
  host key. Library not chosen or checked.
- **VNC:** noVNC is ready for the page. Its core is MPL 2.0: changes to its own files must be published.
- **RDP:** IronRDP is made for the page, MIT or Apache 2.0. Its usual set-up goes through Devolutions Gateway; whether it runs over our tunnel
  directly has to be tried first. Windows Home cannot be the computer that is reached.
- **Limit:** one Beacon computer in that network must be on, signed in and unlocked, as for the tunnel.
- **Risk:** another password typed into our page. It must stay in the page's memory only.

SSH was built on December 29 with the computer's own client instead ([0113](../decisions/0113-ssh-with-the-computers-own-client.md)). Next: VNC, then a trial of RDP.

## Recovery below Windows

For a computer that hangs, does not start, or sits in its BIOS.

- **A KVM device** plugs into the screen and USB. JetKVM about $103, NanoKVM about $40 to $87, PiKVM about $270 to $385 (shop and
  blog prices). They have a web page of their own, so today's tunnel from another computer in the same network reaches it. NanoKVM had serious
  security faults in older firmware; PiKVM has the cleanest record in the reviews read. Never open one to the internet.
- **Intel AMT** is built into some business computers. It needs Intel's own graphics for the picture. Set up from Windows, it shows a code on the
  computer's screen that somebody there must read out; without that code it has to be set up in the computer's firmware. It holds power over the
  machine below Windows, so a mistake is serious. Behaviour on Wi-Fi and when switched off: not checked.
- Whether a computer has it switched on is only shown in its firmware menu. Only its owner should change that.

Next step: test a KVM's page through the tunnel when the owner has one. Building AMT in only after that.

## Mac, Linux, iPhone and iPad

The plan of [0066](../decisions/0066-hosting-beyond-windows-and-android.md) still holds: Linux first, macOS last.

- **Linux:** free. On Wayland somebody at the computer may have to agree each time ([Linux](linux-host.md)).
- **macOS:** the person must allow screen recording and control in the settings, and macOS asks again about every month. No way to allow it for good
  was found. The sign-in screen stays out of reach. It needs a real Mac. Giving it to others needs Apple's membership, $99 a year, with no
  extra fee for the check of each version.
- **iPhone as the viewer:** the website is the way. A native app adds $99 a year and Apple's review, which has its own rule for remote
  desktops (4.2.7; its text was not read).
- **iPhone as the device being helped:** an app can show its screen, within 50 MB of memory. Controlling it is not offered to apps as far as is known;
  Apple's documentation was not found to say so outright.

Next step: go through the site once on a real iPhone or iPad.

## Self-hosting

Exists on paper: [self-hosting](../self-hosting.md) with set-up, first account, backup, restore, update and way back. Trying it
showed that it had fallen behind: the website's image could not be built, and its rules blocked the tunnel, recordings, camera
and microphone. The unattended connection could not be switched on. All of this is fixed, and a test keeps the site equal to the live one. The set-up command and the Compose file check out. Missing:

- a full run on a clean server, start to finish, recorded;
- an installer and a support program that take the server's address without a build of their own. The installer from the account
  ([0107](../decisions/0107-an-installer-that-adds-the-computer.md)) could carry it;
- mail through any provider, not only Resend;
- push to phones from somebody else's server: it depends on the owner's Google project. Not solved.

**A second relay near the other end** costs a small server a month. Not priced, because no line has been measured that needs it.

## Troubleshooting helper

Most of what it needs is measured already: route, delay, loss, asleep or off, health, last reconnect. Fixed rules turn that into one line and one
button: "The line loses 5 % of what is sent. Use less data." It costs nothing, sends nothing anywhere and can be tested.

An AI on top is cheap (Claude Haiku 5.5: $0.10 per million tokens in, $0.50 out) but sends details of a computer to another company and
is a paid service. Not recommended until the rules prove too few.

Built December 29 in `apps/web/src/trouble.ts`: a device that is asleep, off, not connected or offline; no internet here; a way that is blocked,
does not hold or is kept to its own network; lost packets, a long delay with and without the relay, a slow device in front of the person, and
repeated drops. "Use less data" is offered only where the picture takes more than it would then. A line counts as bad only after 15 seconds.

## USB, smart cards and serial ports

- **USB:** the computer needs a driver. usbip-win2 has drivers signed through Microsoft, for Windows 10 and 11; its licence was not confirmed.
  It would put another party's code into the kernel of every computer, and a USB device there can act as a keyboard. A browser can only pass
  on devices it is allowed to touch, and not ordinary drives, keyboards or security keys, so it would need a program on this side too.
- **Own driver:** needs an extended validation certificate (DigiCert $972 a year in one comparison) and Microsoft's signing. Microsoft
  describes the simple kind of signing as meant for testing, not for the public.
- **Smart cards:** the same driver question. Beacon has passkeys for its own sign-in.
- **Serial ports** in Chrome need no driver on this side, but do on the other.

[0111](../decisions/0111-game-controllers.md) said no to a third party's kernel driver for controllers. The same reasons hold here.

## Virtual display (P1 9)

The open Virtual Display Driver (MIT) comes signed for Windows 10 and 11 and is built on Microsoft's own framework for this, which runs outside the
kernel. That is a smaller risk than USB, but still another party's driver. It could give a screen to a computer without one, and
perhaps spare the wait measured in [0071](../decisions/0071-latency-budget-and-direct-video.md).

Next step: on the virtual PC only, measure keystroke to picture with and without it, then decide.

## A publicly trusted certificate

Microsoft's Artifact Signing is about $10 a month for 5,000 signatures; individuals can get it only in the US and Canada (from secondary
sources; Microsoft's own page did not show the price). SignPath signs for free, but only projects that are wholly open source. It would replace
our own certificate for the apps, not for drivers. The owner has said that the self-signed one is enough, so nothing changes unless they say so.

## Sources

- IronRDP: <https://github.com/Devolutions/IronRDP>, <https://docs.devolutions.net/dgw/kb/how-to-articles/launch-rdp-session-web-client/>
- noVNC licence: <https://cdn.jsdelivr.net/npm/novnc-node@0.5.3/LICENSE.txt>
- KVM devices: <https://warpkvm.com/blog/best-kvm-over-ip>, <https://warpkvm.com/blog/where-to-buy-jetkvm>,
  <https://www.alekseialeinikov.com/en/blog/topics/lab/jetkvm-vs-pikvm-vs-nanokvm-ip-kvm-guide>
- Intel AMT: <https://intel.com/AMT>,
  <https://www.intel.com/content/www/us/en/docs/active-management-technology/developer-guide/2021/intel-amt-basic-concepts.html>
- Apple: <https://developer.apple.com/programs/whats-included/>, <https://developer.apple.com/forums/thread/746992>,
  <https://www.macrumors.com/2024/08/15/macos-sequoia-screen-recording-app-permissions/>, <https://developer.apple.com/forums/thread/651367>
- Claude prices: <https://platform.claude.com/docs/en/about-claude/pricing>
- USB: <https://github.com/vadimgrn/usbip-win2>; driver signing:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings>
- Virtual display: <https://github.com/VirtualDrivers/Virtual-Display-Driver>
- Certificates: <https://licenseseat.com/azure-trusted-signing>, <https://signpath.org/terms>,
  <https://www.postquantumfield.com/blog/code-signing-certificates-compared/>
