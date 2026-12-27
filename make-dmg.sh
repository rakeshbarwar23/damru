#!/bin/sh
# Builds Damru as disk images:   sh make-dmg.sh
# target/Damru-<version>.dmg is for Macs with Apple's chips, and the -intel one for both kinds.
# It leaves the Damru that's installed, and one that's open, alone.
set -e
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# The app in target/, as the disk image $1.
image() {
    tmp=$(mktemp -d)
    chmod 755 "$tmp"
    # Moved, so Spotlight finds one Damru and not two.
    mv target/Damru.app "$tmp/Damru.app"
    ln -s /Applications "$tmp/Applications"
    # How its window looks: the app on the left, the Applications folder on the right.
    cp macos/dmg-window "$tmp/.DS_Store"
    hdiutil create -volname Damru -srcfolder "$tmp" -fs HFS+ -format UDZO -ov "$1" >/dev/null
    rm -rf "$tmp"
    hdiutil verify "$1" >/dev/null 2>&1 || { echo "The disk image came out damaged. Try again."; exit 1; }
    echo "Made $PWD/$1"
}

if [ "$(uname -m)" = arm64 ]; then
    sh macos/bundle.sh
    image "target/Damru-$version.dmg"
fi
UNIVERSAL=1 sh macos/bundle.sh
image "target/Damru-$version-intel.dmg"
echo "Open one and drag Damru onto Applications. Made by make-app.sh, the app is in ~/Applications instead: keep one of the two."
open -R "target/Damru-$version-intel.dmg"
