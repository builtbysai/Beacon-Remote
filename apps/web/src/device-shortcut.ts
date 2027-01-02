/**
 * A desktop shortcut to one device (as Beacon View's camera shortcut): an address that names the device and nothing
 * else. No password, session or lasting key is ever in it; opening it signs in and asks for access as Connect does.
 */
type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;

const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const KEY = "beacon-remote:open-device";
/** How long the device waits for a sign-in in this tab. */
const WAIT_MS = 15 * 60_000;

/** The device a shortcut names (#device=…), or null. */
export function deviceFromHash(hash: string): string | null {
  const id = /^#device=([0-9a-fA-F-]{36})$/.exec(hash)?.[1]?.toLowerCase();
  return id && ID.test(id) ? id : null;
}

/** A name that is safe as a file name on Windows, macOS and Linux, and as one line of a shortcut file. */
export function shortcutName(name: string): string {
  const safe = Array.from(
    name
      .replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}<>:"/\\|?*]/gu, " ")
      .replace(/\s+/gu, " ")
      .trim(),
  )
    .slice(0, 48)
    .join("")
    // Windows drops a trailing dot or space from a file name, and a leading dot hides it elsewhere.
    .replace(/^[.\s]+|[.\s]+$/gu, "");
  return safe || "Beacon Remote device";
}

export type Shortcut = { href: string; name: string };

/** The shortcut to a device, or null when this site's address or the id cannot make a safe one. */
export function deviceShortcut(
  origin: string,
  id: string,
  name: string,
): Shortcut | null {
  let parsed: URL;
  try {
    parsed = new URL(origin);
  } catch {
    return null;
  }
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(parsed.hostname);
  if (
    parsed.origin !== origin ||
    !(parsed.protocol === "https:" || (parsed.protocol === "http:" && local)) ||
    !ID.test(id)
  )
    return null;
  return { href: `${origin}/#device=${id}`, name: shortcutName(name) };
}

export type Platform = "windows" | "mac" | "linux" | "phone" | "other";

/** Which kind of shortcut file this computer opens, from what the browser says it runs on. */
export function platformOf(agent: string, touchPoints = 0): Platform {
  if (/Android|iPhone|iPad|iPod|Mobile/.test(agent)) return "phone";
  // An iPad asks for the desktop site and calls itself a Mac, but has a touch screen.
  if (/Macintosh/.test(agent)) return touchPoints > 1 ? "phone" : "mac";
  if (/Windows/.test(agent)) return "windows";
  if (/Linux|X11|CrOS/.test(agent))
    return /CrOS/.test(agent) ? "other" : "linux";
  return "other";
}

const xml = (text: string) =>
  text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

export type ShortcutFile = { name: string; type: string; body: string };

/**
 * The file that opens the shortcut in the default browser: an Internet Shortcut (.url) on Windows with Beacon's icon,
 * a .webloc on a Mac, a link entry (.desktop) on Linux. Null where none applies.
 */
export function shortcutFile(
  platform: Platform,
  shortcut: Shortcut,
  icon: string,
): ShortcutFile | null {
  if (platform === "windows")
    return {
      name: `${shortcut.name}.url`,
      type: "application/octet-stream",
      body: [
        "[InternetShortcut]",
        `URL=${shortcut.href}`,
        `IconFile=${icon}`,
        "IconIndex=0",
        "",
      ].join("\r\n"),
    };
  if (platform === "mac")
    return {
      name: `${shortcut.name}.webloc`,
      type: "application/octet-stream",
      body: [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
        '<plist version="1.0">',
        "<dict>",
        "  <key>URL</key>",
        `  <string>${xml(shortcut.href)}</string>`,
        "</dict>",
        "</plist>",
        "",
      ].join("\n"),
    };
  if (platform === "linux")
    return {
      name: `${shortcut.name}.desktop`,
      type: "application/octet-stream",
      body: [
        "[Desktop Entry]",
        "Version=1.0",
        "Type=Link",
        `Name=${shortcut.name}`,
        `URL=${shortcut.href}`,
        "Icon=web-browser",
        "",
      ].join("\n"),
    };
  return null;
}

function store(): Store | null {
  try {
    return globalThis.sessionStorage ?? null;
  } catch {
    return null;
  }
}

/** Keeps the device a shortcut named for this tab, so it still opens after signing in (Google leaves and comes back). */
export function rememberDevice(
  id: string,
  now = Date.now(),
  to: Store | null = store(),
) {
  try {
    to?.setItem(KEY, JSON.stringify({ id, until: now + WAIT_MS }));
  } catch {
    // Without storage the device opens only when already signed in.
  }
}

/** The device waiting to open in this tab, once: null when none, too old, or not well formed. */
export function takeDevice(
  now = Date.now(),
  from: Store | null = store(),
): string | null {
  try {
    const kept = from?.getItem(KEY);
    from?.removeItem(KEY);
    if (!kept) return null;
    const value: unknown = JSON.parse(kept);
    if (!value || typeof value !== "object") return null;
    const { id, until } = value as { id?: unknown; until?: unknown };
    return typeof id === "string" &&
      ID.test(id) &&
      typeof until === "number" &&
      until > now &&
      until <= now + WAIT_MS
      ? id
      : null;
  } catch {
    return null;
  }
}

/** Whether a device is waiting to open in this tab, without using it up. */
export function deviceWaiting(from: Store | null = store()): boolean {
  try {
    return Boolean(from?.getItem(KEY));
  } catch {
    return false;
  }
}

export type Opening =
  | { kind: "connect" }
  | { kind: "show"; why: "offline" | "removed" }
  | { kind: "gone" };

/**
 * What opening a shortcut does with the device as the list has it now: connect as Connect would, show it when it is
 * offline or removed, or say it is not there (removed and cleared, someone else's, or never in this account).
 */
export function openingFor(
  machine:
    | {
        online: boolean;
        revokedAt?: string | null;
        uninstalledAt?: string | null;
        temporary?: boolean;
      }
    | undefined,
  stale: boolean,
): Opening {
  if (!machine || machine.temporary) return { kind: "gone" };
  if (machine.revokedAt || machine.uninstalledAt)
    return { kind: "show", why: "removed" };
  if (!machine.online || stale) return { kind: "show", why: "offline" };
  return { kind: "connect" };
}
