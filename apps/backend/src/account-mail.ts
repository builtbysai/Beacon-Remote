// What each account email says. The layout is statement-mail.ts.
import { dayAndTime, type AskedFrom } from "./asked-from.js";
import { statementMail } from "./statement-mail.js";

/** An email somebody asked for by typing an address. */
export function requestedMail(
  kind: "verify" | "recover" | "signin" | "existing",
  mail: { to: string; url: string; minutes?: number; from: AskedFrom },
) {
  const now = new Date();
  const zone = mail.from.timeZone;
  const asked = `Asked for ${dayAndTime(now, zone)}`;
  const footer = `Sent to ${mail.to} because someone entered this address on Beacon Remote.`;
  const browser = mail.from.browser ? [`From ${mail.from.browser}`] : [];
  if (kind === "existing")
    return statementMail({
      tone: "go",
      subject: "You already have a Beacon Remote account",
      preview: "Someone tried to sign up with this address.",
      title: "You already have an account.",
      details: [`Sign-up tried ${dayAndTime(now, zone)}`, ...browser],
      note: "If it was you, sign in. If it wasn’t, ignore this email: your account has not changed.",
      action: { label: "Sign in", url: mail.url },
      footer,
    });
  if (!mail.minutes) throw new Error("Missing account mail expiry");
  const until = dayAndTime(new Date(+now + mail.minutes * 60_000), zone);
  const says = {
    verify: {
      subject: "Confirm your email for Beacon Remote",
      title: "Confirm your email.",
      label: "Confirm email",
      note: "This finishes creating your account. If you didn’t sign up, ignore this email and nothing is confirmed.",
    },
    recover: {
      subject: "Reset your Beacon Remote password",
      title: "Choose a new password.",
      label: "Reset password",
      note: "If you didn’t ask for this, ignore this email. Your password has not changed.",
    },
    signin: {
      subject: "Sign in to Beacon Remote",
      title: "Your sign-in link is ready.",
      label: "Sign in",
      note: "If you didn’t ask for it, ignore this email. Nobody can sign in without the link, so don’t forward it.",
    },
  }[kind];
  return statementMail({
    tone: "go",
    subject: says.subject,
    preview: `Works once, until ${until}.`,
    title: says.title,
    details: [asked, ...browser, `Works once, until ${until}`],
    note: says.note,
    action: { label: says.label, url: mail.url },
    footer,
  });
}

/**
 * What the owner is told, in the list behind the bell and by email. Emails marked optional can be switched off in
 * Settings; those marked silent are in the list only; the rest always go out.
 */
export const NOTICES = {
  "passkey-added": {
    title: "A passkey was added.",
    subject: "A passkey was added to your account",
    note: "It can now be used to sign in. If you added it, there is nothing to do.",
  },
  "passkey-removed": {
    title: "A passkey was removed.",
    subject: "A passkey was removed from your account",
    note: "It can no longer sign in. If you removed it, there is nothing to do.",
  },
  "google-connected": {
    title: "Google sign-in was connected.",
    subject: "Google sign-in was connected to your account",
    note: "That Google account can now sign in. If you connected it, there is nothing to do.",
  },
  "google-removed": {
    title: "Google sign-in was removed.",
    subject: "Google sign-in was removed from your account",
    note: "Google can no longer sign in. If you removed it, there is nothing to do.",
  },
  "password-changed": {
    title: "Your password was changed.",
    subject: "Your Beacon Remote password was changed",
    note: "Every browser was signed out. If you changed it, there is nothing to do.",
  },
  "two-step-on": {
    title: "Two-step sign-in was turned on.",
    subject: "Two-step sign-in was turned on",
    note: "Your other browsers were signed out. If you turned it on, there is nothing to do.",
  },
  "two-step-off": {
    title: "Two-step sign-in was turned off.",
    subject: "Two-step sign-in was turned off",
    note: "A code is no longer asked for. If you turned it off, there is nothing to do.",
  },
  "code-failed": {
    title: "Someone entered wrong sign-in codes.",
    subject: "Wrong sign-in codes were entered for your account",
    note: "They got past the first step, so they may know your password or can read your email. Codes are refused for 15 minutes.",
  },
  "browser-waiting": {
    title: "A new browser asks to open your devices.",
    subject: "A new browser asks to open your devices",
    note: "It cannot open them until you approve it.",
    silent: true,
  },
  "browser-approved": {
    title: "A browser can now open your devices.",
    subject: "A browser was approved for your devices",
    note: "If you approved it, there is nothing to do.",
  },
  "helper-added": {
    title: "Someone can now help on your devices.",
    subject: "Someone was given access to your devices",
    note: "If you gave this access, there is nothing to do.",
    optional: true,
  },
  "helper-administrator": {
    title: "Someone can now answer administrator prompts.",
    subject: "Someone was given administrator access to your device",
    note: "If you gave this access, there is nothing to do. If not, remove it now.",
  },
  "computer-added": {
    title: "A device was added.",
    subject: "A device was added to your account",
    note: "If you added it, there is nothing to do.",
    optional: true,
  },
  "computer-removed": {
    title: "A device was removed.",
    subject: "A device was removed from your account",
    note: "It can no longer be reached through Beacon Remote.",
    optional: true,
  },
  "helper-connected": {
    title: "Someone connected to a device.",
    subject: "Someone connected to your device",
    note: "If you know about it, there is nothing to do.",
    silent: true,
  },
  "helper-removed": {
    title: "Someone can no longer help on a device.",
    subject: "Access to your device was removed",
    note: "They can no longer connect to it.",
    silent: true,
  },
  "computer-offline": {
    title: "A device went offline.",
    subject: "A device went offline",
    note: "It has not been heard from for five minutes.",
    silent: true,
  },
  "computer-online": {
    title: "A device is back online.",
    subject: "A device is back online",
    note: "It can be reached again.",
    silent: true,
  },
  "drive-low": {
    title: "A drive is almost full.",
    subject: "A drive is almost full",
    note: "Free up some space on it.",
    silent: true,
  },
  "copy-finished": {
    title: "Copy finished.",
    subject: "A copy between your devices finished",
    note: "The file is in Downloads › Beacon Remote.",
    silent: true,
  },
  "copy-stopped": {
    title: "Copy stopped.",
    subject: "A copy between your devices stopped",
    note: "Files on either device says why.",
    silent: true,
  },
  "terminal-finished": {
    title: "A terminal finished its work.",
    subject: "A terminal finished its work",
    note: "It ran on after the connection ended, and ended by itself.",
    silent: true,
  },
  "terminal-stopped": {
    title: "A terminal was ended.",
    subject: "A terminal that ran on was ended",
    note: "It ran on after the connection ended.",
    silent: true,
  },
} as const satisfies Record<
  string,
  {
    title: string;
    subject: string;
    note: string;
    optional?: true;
    silent?: true;
  }
>;
export type NoticeKind = keyof typeof NOTICES;

export function noticeMail(
  kind: NoticeKind,
  mail: {
    id: string;
    to: string;
    origin: string;
    at: Date;
    detail: string[];
    from: AskedFrom;
  },
) {
  const says = NOTICES[kind];
  const at = dayAndTime(mail.at, mail.from.timeZone);
  const optional = "optional" in says;
  return statementMail({
    tone: optional ? "go" : "alert",
    subject: says.subject,
    preview: [...mail.detail, mail.from.browser, at].filter(Boolean).join(", "),
    title: says.title,
    details: [
      ...mail.detail,
      ...(mail.from.browser ? [`From ${mail.from.browser}`] : []),
      at,
    ],
    note: says.note,
    action: { label: "Review activity", url: `${mail.origin}/#activity` },
    second: {
      label: "This wasn’t me",
      url: `${mail.origin}/#notice=${mail.id}`,
      why: "Opens this change after you sign in, and helps you secure your account.",
    },
    footer: `Sent to ${mail.to} about your Beacon Remote account.${optional ? " You can switch these off in Settings." : ""}`,
  });
}
