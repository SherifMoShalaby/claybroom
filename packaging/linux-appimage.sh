#!/bin/sh
# Pack an already-built target/release/claybroom into dist/Claybroom-v<version>-linux-x64.AppImage.
# Run on x86_64 Linux after `cargo build --release`: sh packaging/linux-appimage.sh
# ponytail: GTK 3 and libayatana-appindicator3 come from the system, as with the .tar.gz.
# Bundle them (linuxdeploy + its gtk plugin) if people on bare distros ask.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OUT="dist/Claybroom-v$VERSION-linux-x64.AppImage"
DIR=dist/Claybroom.AppDir
TOOL=dist/appimagetool
# Pinned, with its checksum, so a changed download fails the build instead of shipping.
TOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
TOOL_SHA=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0

rm -rf "$DIR" "$OUT"
mkdir -p "$DIR/usr/bin"
cp target/release/claybroom "$DIR/usr/bin/"
"$DIR/usr/bin/claybroom" --write-icon "$DIR/claybroom.png" 256
ln -s usr/bin/claybroom "$DIR/AppRun"
cat > "$DIR/claybroom.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Claybroom
Comment=Free, open-source disk cleaner
Exec=claybroom
Icon=claybroom
Categories=Utility;System;
Terminal=false
DESKTOP

[ -x "$TOOL" ] || { curl -fsSL -o "$TOOL" "$TOOL_URL" && chmod +x "$TOOL"; }
echo "$TOOL_SHA  $TOOL" | sha256sum -c -
# CI runners have no FUSE, so the tool unpacks itself instead of mounting.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$TOOL" "$DIR" "$OUT"
rm -rf "$DIR"
echo "$OUT"
