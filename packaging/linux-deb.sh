#!/bin/sh
# Pack an already-built target/release/claybroom into dist/Claybroom-v<version>-linux-x64.deb for
# Debian and Ubuntu. Run on x86_64 Linux after `cargo build --release`: sh packaging/linux-deb.sh
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OUT="dist/Claybroom-v$VERSION-linux-x64.deb"
ROOT=dist/deb-root

rm -rf "$ROOT" "$OUT"
mkdir -p "$ROOT/DEBIAN" "$ROOT/usr/bin" "$ROOT/usr/share/applications" \
  "$ROOT/usr/share/icons/hicolor/256x256/apps" "$ROOT/usr/share/doc/claybroom"
install -m 755 target/release/claybroom "$ROOT/usr/bin/claybroom"
"$ROOT/usr/bin/claybroom" --write-icon "$ROOT/usr/share/icons/hicolor/256x256/apps/claybroom.png" 256
cp LICENSE "$ROOT/usr/share/doc/claybroom/copyright"
cat > "$ROOT/usr/share/applications/claybroom.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Claybroom
Comment=Free, open-source disk cleaner
Exec=claybroom
Icon=claybroom
Categories=Utility;System;
Terminal=false
DESKTOP

# Linked libraries (readelf) plus the ones loaded at run time: the window (X11/Wayland, EGL,
# xkbcommon) and the tray (Ayatana AppIndicator). glibc 2.39 = what the ubuntu-24.04 build needs.
cat > "$ROOT/DEBIAN/control" <<CONTROL
Package: claybroom
Version: $VERSION
Architecture: amd64
Maintainer: Claybroom contributors <claybroom@users.noreply.github.com>
Section: utils
Priority: optional
Homepage: https://github.com/SherifMoShalaby/claybroom
Installed-Size: $(du -sk "$ROOT/usr" | cut -f1)
Depends: libc6 (>= 2.39), libgcc-s1, libgtk-3-0t64 | libgtk-3-0, libayatana-appindicator3-1, libxkbcommon0, libxkbcommon-x11-0, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libwayland-client0, libwayland-egl1
Description: Free, open-source disk cleaner
 Finds app caches, logs, old downloads, duplicates and large files, shows what
 is safe to clean, and moves personal files to the Trash instead of deleting them.
CONTROL

dpkg-deb --root-owner-group --build "$ROOT" "$OUT" >/dev/null
rm -rf "$ROOT"
echo "$OUT"
