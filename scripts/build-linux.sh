#!/usr/bin/env bash
# Builds the Linux app as a .deb into dist/. Build on the oldest system it should run on: a newer C library is not
# accepted by older ones. scripts/linux-builder.Dockerfile is one, and then the commit and its date (YYYYMMDDHHMM) come
# in as BEACON_SOURCE_COMMIT and BEACON_SOURCE_DATE. Needs Rust, libgtk-4-dev, nasm, python3 and dpkg-dev.
set -euo pipefail
cd "$(dirname "$0")/.."
export BEACON_SOURCE_COMMIT="${BEACON_SOURCE_COMMIT:-$(git rev-parse HEAD)}"
built="${BEACON_SOURCE_DATE:-$(git show -s --format=%cd --date=format:%Y%m%d%H%M "$BEACON_SOURCE_COMMIT")}"
short="${BEACON_SOURCE_COMMIT:0:8}"
architecture="$(dpkg --print-architecture)"
target="${CARGO_TARGET_DIR:-target}"
cargo build --release --locked -p beacon-remote-linux -p beacon-remote-session

folder="$(mktemp -d)"
trap 'rm -rf "$folder"' EXIT
chmod 755 "$folder"
root="$folder/root"
lib="$root/usr/lib/beacon-remote"
install -Dm755 -t "$lib" "$target/release/beacon-remote" "$target/release/beacon-remote-session"
strip "$lib"/*
# Which build this is, for the check for a newer one.
printf '{"commit":"%s"}\n' "$short" > "$lib/manifest.json"
install -d "$root/usr/bin"
ln -s ../lib/beacon-remote/beacon-remote "$root/usr/bin/beacon-remote"
install -Dm644 -t "$root/usr/share/applications" apps/linux-host/package/beacon-remote.desktop
install -Dm644 -t "$root/usr/share/icons/hicolor/scalable/apps" apps/linux-host/package/beacon-remote.svg

install -d "$root/usr/share/doc/beacon-remote"
python3 scripts/linux-copyright.py > "$root/usr/share/doc/beacon-remote/copyright"
chmod 644 "$root/usr/share/doc/beacon-remote/copyright"

# What the programs are linked with, by package name.
mkdir "$folder/debian"
printf 'Source: beacon-remote\n\nPackage: beacon-remote\nArchitecture: %s\n' "$architecture" > "$folder/debian/control"
needs="$(cd "$folder" && dpkg-shlibdeps -O root/usr/lib/beacon-remote/beacon-remote* | sed -n 's/^shlibs:Depends=//p')"
install -d "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: beacon-remote
Version: 0.1.0+$built.$short
Architecture: $architecture
Maintainer: Beacon Remote <https://remote.builtbysai.com>
Depends: $needs, desktop-file-utils, librsvg2-common, systemd, xdg-utils
Section: net
Priority: optional
Homepage: https://remote.builtbysai.com
Description: Let people you allow see and use this computer
 Asks before the screen is shared, shows that it is, and stops at once.
CONTROL
mkdir -p dist
dpkg-deb --build --root-owner-group "$root" "dist/BeaconRemote-$short-$architecture.deb"
