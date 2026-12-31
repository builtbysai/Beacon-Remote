// Writes the downloads manifest for a built development package, and signs it for host updates
// (ADR 0028) when a private key is given. Usage:
//   node scripts/publish-download.mjs dist/BeaconRemoteDevelopment-<commit>[-signin-media].zip <out-dir> [key.pem] [dist/BeaconRemoteSetup-<commit>[-signin-media].exe] [dist/BeaconRemoteDevelopment-<commit>[-signin-media]-trust]
// The last argument is the folder `scripts/Beacon-Signing.ps1 -Action Package` wrote (ADR 0035): its public certificate
// and Trust-BeaconRemote.ps1 are published beside the installer and described in the manifest.
// The seventh argument is the signed Android host APK of the same commit (scripts/Beacon-Android.ps1 -Action Build) and the
// eighth its signing certificate's SHA-256, published beside the Windows build and described in the manifest.
// The ninth is the Linux package of the same commit (scripts/build-linux.sh).
// Copy the zip (and the installer), then manifest.json and manifest.sig, to the server's /opt/beacon-remote/downloads
// (manifest.json and manifest.sig last, in that order, so a signature never refers to a missing zip).
import {
  createHash,
  createPrivateKey,
  sign,
  X509Certificate,
} from "node:crypto";
import {
  copyFileSync,
  mkdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { basename, join } from "node:path";

const [
  zip,
  out,
  keyPath,
  installerPath,
  trustDir,
  androidApk,
  androidSigner,
  linuxDeb,
] = process.argv.slice(2);
if (!zip || !out)
  throw new Error("usage: publish-download.mjs <zip> <out-dir>");
// The sign-in build (`-signin-media`, ADR 0068's one connection) is published under the plain names that hosts' updater
// and the downloads page accept; the version says which build it is, and the SHA-256 pins the exact bytes.
const match =
  /^BeaconRemoteDevelopment-([a-f0-9]{8,40})(-signin-media)?\.zip$/.exec(
    basename(zip),
  );
if (!match) throw new Error("unexpected package name");
const variant = match[2] ?? "";
const file = `BeaconRemoteDevelopment-${match[1]}.zip`;
const bytes = readFileSync(zip);
mkdirSync(out, { recursive: true });
copyFileSync(zip, join(out, file));
// The double-click installer (ADR 0030) carries the same programs as the zip, so it must be the same commit.
let installer;
if (installerPath) {
  if (basename(installerPath) !== `BeaconRemoteSetup-${match[1]}${variant}.exe`)
    throw new Error(
      "installer must be BeaconRemoteSetup-<same commit and build>.exe",
    );
  const name = `BeaconRemoteSetup-${match[1]}.exe`;
  const exe = readFileSync(installerPath);
  copyFileSync(installerPath, join(out, name));
  installer = {
    file: name,
    bytes: exe.length,
    sha256: createHash("sha256").update(exe).digest("hex"),
  };
}
// Beacon Remote's own signing certificate and the one-file script that trusts it on other computers.
let signing;
if (trustDir) {
  const cer = readFileSync(join(trustDir, "beacon-remote-signing.cer"));
  const script = readFileSync(join(trustDir, "Trust-BeaconRemote.ps1"));
  copyFileSync(
    join(trustDir, "beacon-remote-signing.cer"),
    join(out, "beacon-remote-signing.cer"),
  );
  copyFileSync(
    join(trustDir, "Trust-BeaconRemote.ps1"),
    join(out, "Trust-BeaconRemote.ps1"),
  );
  const sha256 = createHash("sha256").update(cer).digest("hex");
  if (!script.toString("utf8").includes(sha256.toUpperCase()))
    throw new Error(
      "Trust-BeaconRemote.ps1 was not built for this certificate",
    );
  signing = {
    certificate: "beacon-remote-signing.cer",
    sha256,
    script: "Trust-BeaconRemote.ps1",
    scriptSha256: createHash("sha256").update(script).digest("hex"),
    notAfter: new Date(new X509Certificate(cer).validTo).toISOString(),
  };
}
let android;
if (keyPath) {
  // Every release carries every app, all from one commit (owner, December 27, 2026).
  if (!installer || !androidApk || !linuxDeb)
    throw new Error(
      "a release needs the Windows installer, the Android app and the Linux package",
    );
  // A signed release carries Beacon Remote's signing certificate: the Windows programs check their own publisher
  // against the one built in, and a build made without it has nothing to check against.
  if (!trustDir)
    throw new Error(
      "a release needs the signing certificate folder (build with -RequireSigning)",
    );
}
if (androidApk) {
  const name = basename(androidApk);
  if (name !== `BeaconRemoteHost-${match[1].slice(0, 8)}.apk`)
    throw new Error("Android host must be BeaconRemoteHost-<same commit>.apk");
  const apk = readFileSync(androidApk);
  copyFileSync(androidApk, join(out, name));
  android = {
    file: name,
    bytes: apk.length,
    sha256: createHash("sha256").update(apk).digest("hex"),
    ...(androidSigner && /^[a-f0-9]{64}$/.test(androidSigner)
      ? { signer: androidSigner }
      : {}),
  };
}
let linux;
if (linuxDeb) {
  const name = basename(linuxDeb);
  if (name !== `BeaconRemote-${match[1].slice(0, 8)}-amd64.deb`)
    throw new Error(
      "Linux package must be BeaconRemote-<same commit>-amd64.deb",
    );
  const deb = readFileSync(linuxDeb);
  copyFileSync(linuxDeb, join(out, name));
  linux = {
    file: name,
    bytes: deb.length,
    sha256: createHash("sha256").update(deb).digest("hex"),
  };
}
const manifest =
  JSON.stringify(
    {
      version: `development-${match[1]}${variant}`,
      commit: match[1],
      file,
      bytes: statSync(zip).size,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      ...(installer ? { installer } : {}),
      ...(signing ? { signing } : {}),
      ...(android ? { android } : {}),
      ...(linux ? { linux } : {}),
      // Hosts only accept a feed newer than the last one they installed, so an old signed manifest
      // cannot be replayed to roll them back.
      sequence: Math.floor(Date.now() / 1000),
      publishedAt: new Date().toISOString(),
    },
    null,
    2,
  ) + "\n";
writeFileSync(join(out, "manifest.json"), manifest);
if (keyPath) {
  const key = createPrivateKey(readFileSync(keyPath));
  writeFileSync(
    join(out, "manifest.sig"),
    sign(null, Buffer.from(manifest), key).toString("base64") + "\n",
  );
  console.log(`Signed ${join(out, "manifest.json")}`);
}
console.log(`Wrote ${join(out, "manifest.json")}`);
