#!/bin/sh
# Builds Damru as a disk image, for Apple and Intel Macs both:   sh make-dmg.sh
# It leaves the Damru that's installed, and one that's open, alone.
set -e
cd "$(dirname "$0")"
UNIVERSAL=1 sh macos/bundle.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dmg="target/Damru-$version.dmg"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
chmod 755 "$tmp"
# Moved, so Spotlight finds one Damru and not two.
mv target/Damru.app "$tmp/Damru.app"
ln -s /Applications "$tmp/Applications"
# How its window looks: the app on the left, the Applications folder on the right.
cp macos/dmg-window "$tmp/.DS_Store"
hdiutil create -volname Damru -srcfolder "$tmp" -fs HFS+ -format UDZO -ov "$dmg" >/dev/null
hdiutil verify "$dmg" >/dev/null 2>&1 || { echo "The disk image came out damaged. Try again."; exit 1; }
echo "Made $PWD/$dmg"
echo "Open it and drag Damru onto Applications. Made by make-app.sh, the app is in ~/Applications instead: keep one of the two."
open -R "$dmg"
