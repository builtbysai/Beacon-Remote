import assert from "node:assert/strict";
import test from "node:test";
import {
  deviceFromHash,
  deviceShortcut,
  openingFor,
  platformOf,
  rememberDevice,
  shortcutFile,
  shortcutName,
  takeDevice,
} from "../src/device-shortcut.js";

const origin = "https://remote.example.test";
const id = "0f8fad5b-d9cb-469f-a165-70867728950e";

function storage() {
  const items = new Map<string, string>();
  return {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => void items.set(key, value),
    removeItem: (key: string) => void items.delete(key),
    items,
  };
}

test("a shortcut's address names the device and nothing else", () => {
  const shortcut = deviceShortcut(origin, id, "Office PC")!;
  assert.deepEqual(shortcut, {
    href: `${origin}/#device=${id}`,
    name: "Office PC",
  });
  // Nothing that could open the device by itself: no query, no token, no path, the id in the fragment only.
  const parsed = new URL(shortcut.href);
  assert.equal(parsed.search, "");
  assert.equal(parsed.pathname, "/");
  assert.equal(parsed.username + parsed.password, "");
  assert.equal(deviceFromHash(parsed.hash), id);

  // Only this site's own address, over HTTPS (plain HTTP on this computer for development), and only a real id.
  for (const wrong of [
    "http://remote.example.test",
    "https://remote.example.test/",
    "https://user:pass@remote.example.test",
    "javascript:alert(1)",
    "not an address",
  ])
    assert.equal(deviceShortcut(wrong, id, "x"), null, wrong);
  assert.ok(deviceShortcut("http://localhost:5174", id, "x"));
  assert.ok(deviceShortcut("http://127.0.0.1:5174", id, "x"));
  for (const bad of ["", "1", `${id}&token=secret`, id.toUpperCase(), "../x"])
    assert.equal(deviceShortcut(origin, bad, "x"), null, bad);
});

test("the device's name becomes a safe file name and one line", () => {
  assert.equal(shortcutName('Sai\'s "work" PC\\/:*?<>|'), "Sai's work PC");
  assert.equal(
    shortcutName("line\nbreak\rhere\u2028end"),
    "line break here end",
  );
  assert.equal(shortcutName("  ..hidden.  "), "hidden");
  assert.equal(shortcutName("\u202emoc.exe"), "moc.exe");
  assert.equal(shortcutName(""), "Beacon Remote device");
  assert.equal(shortcutName("x".repeat(80)).length, 48);
  assert.equal(shortcutName("💻".repeat(60)), "💻".repeat(48));
});

test("each computer gets the shortcut file it opens, with Beacon's icon on Windows", () => {
  const shortcut = deviceShortcut(origin, id, "Office PC")!;
  const icon = `${origin}/favicon.ico`;
  const windows = shortcutFile("windows", shortcut, icon)!;
  assert.equal(windows.name, "Office PC.url");
  assert.equal(
    windows.body,
    `[InternetShortcut]\r\nURL=${shortcut.href}\r\nIconFile=${icon}\r\nIconIndex=0\r\n`,
  );
  const mac = shortcutFile("mac", shortcut, icon)!;
  assert.equal(mac.name, "Office PC.webloc");
  assert.match(mac.body, new RegExp(`<string>${shortcut.href}</string>`));
  const linux = shortcutFile("linux", shortcut, icon)!;
  assert.equal(linux.name, "Office PC.desktop");
  assert.match(linux.body, /^Type=Link$/m);
  assert.match(linux.body, new RegExp(`^URL=${shortcut.href}$`, "m"));
  // A name cannot add a line, and so cannot turn a link entry into a program to run.
  const sneaky = deviceShortcut(origin, id, "x\nType=Application\nExec=sh")!;
  assert.doesNotMatch(shortcutFile("linux", sneaky, icon)!.body, /^Exec=/m);
  assert.equal(shortcutFile("phone", shortcut, icon), null);
  assert.equal(shortcutFile("other", shortcut, icon), null);
  // Only the device's address (and Beacon's icon) from this site goes in.
  for (const file of [windows, mac, linux])
    for (const found of file.body.match(/https?:\/\/[^\s<"]+/g) ?? [])
      assert.ok(
        [shortcut.href, icon].includes(found) ||
          found === "http://www.apple.com/DTDs/PropertyList-1.0.dtd",
        found,
      );
});

test("the kind of computer comes from the browser's own description", () => {
  const chrome = (system: string) =>
    `Mozilla/5.0 (${system}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36`;
  assert.equal(platformOf(chrome("Windows NT 10.0; Win64; x64")), "windows");
  assert.equal(platformOf(chrome("Macintosh; Intel Mac OS X 10_15_7")), "mac");
  assert.equal(
    platformOf(chrome("Macintosh; Intel Mac OS X 10_15_7"), 5),
    "phone",
  );
  assert.equal(platformOf(chrome("X11; Linux x86_64")), "linux");
  assert.equal(platformOf(chrome("X11; CrOS x86_64 14541.0.0")), "other");
  assert.equal(platformOf(chrome("Linux; Android 15; Pixel 9")), "phone");
  assert.equal(
    platformOf("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)"),
    "phone",
  );
});

test("the device waits for a sign-in in this tab once, for fifteen minutes", () => {
  const store = storage();
  const now = 1_800_000_000_000;
  assert.equal(takeDevice(now, store), null);
  rememberDevice(id, now, store);
  assert.equal(takeDevice(now + 60_000, store), id);
  assert.equal(takeDevice(now + 60_000, store), null, "used once");
  rememberDevice(id, now, store);
  assert.equal(takeDevice(now + 15 * 60_000 + 1, store), null, "too old");
  store.setItem(
    "beacon-remote:open-device",
    JSON.stringify({ id, until: now + 24 * 3600_000 }),
  );
  assert.equal(takeDevice(now, store), null, "a time too far ahead");
  store.setItem(
    "beacon-remote:open-device",
    JSON.stringify({ id: "../settings", until: now + 1000 }),
  );
  assert.equal(takeDevice(now, store), null);
  store.setItem("beacon-remote:open-device", "{not json");
  assert.equal(takeDevice(now, store), null);
  assert.equal(deviceFromHash(`#device=${id}&x=1`), null);
  assert.equal(deviceFromHash(`#device=${id.toUpperCase()}`), id);
});

test("opening a shortcut connects only to a device that is there, online and not removed", () => {
  assert.deepEqual(openingFor({ online: true }, false), { kind: "connect" });
  assert.deepEqual(openingFor({ online: false }, false), {
    kind: "show",
    why: "offline",
  });
  assert.deepEqual(openingFor({ online: true }, true), {
    kind: "show",
    why: "offline",
  });
  assert.deepEqual(
    openingFor({ online: true, revokedAt: "2027-01-01T00:00:00Z" }, false),
    { kind: "show", why: "removed" },
  );
  assert.deepEqual(
    openingFor({ online: false, uninstalledAt: "2027-01-01T00:00:00Z" }, false),
    { kind: "show", why: "removed" },
  );
  assert.deepEqual(openingFor({ online: true, temporary: true }, false), {
    kind: "gone",
  });
  assert.deepEqual(openingFor(undefined, false), { kind: "gone" });
});
