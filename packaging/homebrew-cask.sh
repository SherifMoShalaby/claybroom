#!/bin/sh
# Write dist/claybroom.rb, a Homebrew cask for the .dmg that packaging/macos-dmg.sh made.
# It belongs in a tap (a repo named homebrew-claybroom). homebrew/cask itself only takes apps
# that pass Gatekeeper, so Claybroom goes there once it is notarised.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DMG="dist/Claybroom-v$VERSION.dmg"
SHA=$(shasum -a 256 "$DMG" | cut -d' ' -f1)

cat > dist/claybroom.rb <<CASK
cask "claybroom" do
  version "$VERSION"
  sha256 "$SHA"

  url "https://github.com/SherifMoShalaby/claybroom/releases/download/v#{version}/Claybroom-v#{version}.dmg"
  name "Claybroom"
  desc "Free, open-source disk cleaner"
  homepage "https://github.com/SherifMoShalaby/claybroom"

  depends_on :macos

  app "Claybroom.app"

  uninstall launchctl: "io.github.claybroom.schedule"

  zap trash: [
    "~/Library/Application Support/Claybroom",
    "~/Library/LaunchAgents/io.github.claybroom.schedule.plist",
    "~/Library/Services/Find duplicates with Claybroom.workflow",
  ]
end
CASK
echo dist/claybroom.rb
