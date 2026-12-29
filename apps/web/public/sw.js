// Lets the installed app start without a network, and faster with one. It keeps only the site's own public files: never
// anything under /api, no downloads and nothing about a person or a computer.
const CACHE = "beacon-remote-1";
const SHELL = [
  "/",
  "/appearance.js",
  "/app.webmanifest",
  "/favicon.svg",
  "/beacon-mark-192.png",
  "/fonts/atkinson-next-var.woff2",
];
const MOST_FILES = 60;
const NETWORK_WAIT = 4000;

const isPage = (response) =>
  (response.headers.get("content-type") ?? "").includes("text/html");
const scripts = (html) =>
  [...html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)].map(([, at]) => at);

async function keepPage(response) {
  const cache = await caches.open(CACHE);
  const html = await response.clone().text();
  // The page is kept only together with the files that it needs.
  await Promise.all(
    scripts(html).map(async (at) => {
      if (await cache.match(at)) return;
      const file = await fetch(at);
      if (!file.ok || isPage(file)) throw new Error("not a file");
      await cache.put(at, file);
    }),
  );
  await cache.put("/", response);
  const files = (await cache.keys()).filter(({ url }) =>
    new URL(url).pathname.startsWith("/assets/"),
  );
  const needed = new Set(scripts(html));
  for (const file of files.slice(0, Math.max(0, files.length - MOST_FILES)))
    if (!needed.has(new URL(file.url).pathname)) await cache.delete(file);
}

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE);
      await cache.addAll(
        SHELL.slice(1).map((at) => new Request(at, { cache: "reload" })),
      );
      await keepPage(await fetch("/", { cache: "reload" }));
      await self.skipWaiting();
    })(),
  );
});
self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys())
        if (name !== CACHE) await caches.delete(name);
      await self.clients.claim();
    })(),
  );
});

/** The network's answer, or what was kept if there is none within a few seconds. */
async function page(event) {
  const kept = await caches.match("/");
  const asked = fetch(event.request).then((response) => {
    if (response.ok && isPage(response))
      event.waitUntil(keepPage(response.clone()).catch(() => {}));
    return response;
  });
  if (!kept) return asked;
  asked.catch(() => {});
  const late = new Promise((resolve) =>
    setTimeout(() => resolve(kept), NETWORK_WAIT),
  );
  return Promise.race([asked.catch(() => kept), late]);
}
async function file(request, keep) {
  const cache = await caches.open(CACHE);
  const kept = await cache.match(request);
  // A file under /assets/ never changes: its name does.
  if (kept && keep) return kept;
  try {
    const response = await fetch(request);
    if (response.ok && !isPage(response))
      await cache.put(request, response.clone());
    return response;
  } catch (error) {
    if (kept) return kept;
    throw error;
  }
}

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const { origin, pathname } = new URL(request.url);
  if (request.method !== "GET" || origin !== self.location.origin) return;
  if (request.mode === "navigate") {
    if (pathname === "/") event.respondWith(page(event));
  } else if (pathname.startsWith("/assets/"))
    event.respondWith(file(request, true));
  else if (SHELL.includes(pathname) && pathname !== "/")
    event.respondWith(file(request, false));
});

// "Files copied": back to the page that said it.
self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  event.waitUntil(
    (async () => {
      const [open] = await self.clients.matchAll({
        type: "window",
        includeUncontrolled: true,
      });
      if (open) await open.focus();
    })(),
  );
});
