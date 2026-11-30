#!/bin/sh
# Write the winget manifests for this version into dist/winget/ (and zip them), for a pull
# request to microsoft/winget-pkgs under manifests/c/Claybroom/Claybroom/<version>/.
# Needs dist/claybroom.exe (the same bytes as the versioned download, under a name that also
# exists on manual runs). Runs in Git Bash on Windows, or anywhere with sha256sum.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
EXE="Claybroom-v$VERSION-windows-x64.exe"
SHA=$(sha256sum dist/claybroom.exe | cut -d' ' -f1 | tr a-f A-F)
ID=Claybroom.Claybroom
# The schema wingetcreate writes today; bump when winget-pkgs moves on.
MV=1.12.0
D=dist/winget
rm -rf "$D" && mkdir -p "$D"

cat > "$D/$ID.yaml" <<YAML
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.version.$MV.schema.json
PackageIdentifier: $ID
PackageVersion: $VERSION
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $MV
YAML

cat > "$D/$ID.installer.yaml" <<YAML
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.installer.$MV.schema.json
PackageIdentifier: $ID
PackageVersion: $VERSION
InstallerType: portable
Commands:
- claybroom
Installers:
- Architecture: x64
  InstallerUrl: https://github.com/SherifMoShalaby/claybroom/releases/download/v$VERSION/$EXE
  InstallerSha256: $SHA
ManifestType: installer
ManifestVersion: $MV
YAML

cat > "$D/$ID.locale.en-US.yaml" <<YAML
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.defaultLocale.$MV.schema.json
PackageIdentifier: $ID
PackageVersion: $VERSION
PackageLocale: en-US
Publisher: Claybroom contributors
PublisherUrl: https://github.com/SherifMoShalaby/claybroom
PackageName: Claybroom
PackageUrl: https://github.com/SherifMoShalaby/claybroom
License: MIT
LicenseUrl: https://github.com/SherifMoShalaby/claybroom/blob/master/LICENSE
ShortDescription: Free, open-source disk cleaner for macOS, Windows and Linux
Moniker: claybroom
Tags:
- cleaner
- disk-space
- duplicates
- privacy
ReleaseNotesUrl: https://github.com/SherifMoShalaby/claybroom/releases/tag/v$VERSION
ManifestType: defaultLocale
ManifestVersion: $MV
YAML

(cd dist && rm -f "Claybroom-v$VERSION-winget.zip" && 7z a -tzip "Claybroom-v$VERSION-winget.zip" ./winget/* >/dev/null 2>&1 || zip -qj "Claybroom-v$VERSION-winget.zip" winget/*)
echo "$D"
