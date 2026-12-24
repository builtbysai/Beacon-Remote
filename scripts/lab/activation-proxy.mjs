// Temporary: lets the lab VM reach Microsoft's activation and certificate servers only. Ends by itself.
import http from "node:http";
import net from "node:net";
const ok = (h) =>
  /^([a-z0-9-]+\.)*(sls\.microsoft\.com|digicert\.com)$/i.test(h) ||
  [
    "go.microsoft.com",
    "crl.microsoft.com",
    "www.microsoft.com",
    "ocsp.msocsp.com",
    "oneocsp.microsoft.com",
    "ctldl.windowsupdate.com",
  ].includes(h.toLowerCase());
const server = http.createServer((q, r) => {
  let u;
  try {
    u = new URL(q.url);
  } catch {
    r.writeHead(400).end();
    return;
  }
  if (u.protocol !== "http:" || !ok(u.hostname)) {
    console.log("refused", u.hostname);
    r.writeHead(403).end();
    return;
  }
  console.log("http", u.hostname);
  q.pipe(
    http
      .request(u, { method: q.method, headers: q.headers }, (a) => {
        r.writeHead(a.statusCode, a.headers);
        a.pipe(r);
      })
      .on("error", () => r.destroy()),
  );
});
server.on("connect", (q, s) => {
  const [h, p] = q.url.split(":");
  s.on("error", () => {});
  if (p !== "443" || !ok(h)) {
    console.log("refused", q.url);
    s.end("HTTP/1.1 403 Forbidden\r\n\r\n");
    return;
  }
  console.log("https", h);
  const o = net.connect(443, h, () => {
    s.write("HTTP/1.1 200 OK\r\n\r\n");
    o.pipe(s);
    s.pipe(o);
  });
  o.on("error", () => s.destroy());
});
server.listen(3129, "127.0.0.1");
setTimeout(() => process.exit(0), 90000);
