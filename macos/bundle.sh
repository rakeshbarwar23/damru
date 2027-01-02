#!/bin/sh
# Builds target/Damru.app. For make-app.sh and make-dmg.sh, which run it from the folder above.
# After ytm-rs's macos/bundle.sh. It's signed for this Mac only.
set -e
# UNIVERSAL=1 (make-dmg.sh): for Macs with Apple's chips and with Intel's, in one app.
if [ -n "$UNIVERSAL" ]; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    # What make-app.sh has built for this Mac is used as it is.
    cargo build --release
    if [ "$(uname -m)" = arm64 ]; then other=x86_64-apple-darwin; else other=aarch64-apple-darwin; fi
    cargo build --release --target $other
    mkdir -p target/universal
    lipo -create -output target/universal/damru target/release/damru target/$other/release/damru
    program=target/universal/damru
else
    cargo build --release
    program=target/release/damru
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=target/Damru.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$program" "$app/Contents/MacOS/damru"
sed "s/@VERSION@/$version/g" macos/Info.plist > "$app/Contents/Info.plist"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
set="$tmp/damru.iconset"
mkdir "$set"
for spec in 16:16x16 32:16x16@2x 32:32x32 64:32x32@2x 128:128x128 256:128x128@2x 256:256x256 512:256x256@2x 512:512x512 1024:512x512@2x; do
    # The smallest have a drawing of their own, with a thicker cord and bigger beads.
    case "$spec" in 16:*|32:*) art=assets/icon/app-small.png ;; *) art=assets/icon/app-1024.png ;; esac
    sips -z "${spec%%:*}" "${spec%%:*}" "$art" --out "$set/icon_${spec#*:}.png" >/dev/null
done
iconutil -c icns "$set" -o "$app/Contents/Resources/damru.icns"
# With an Apple certificate (free: Xcode, Settings, Accounts, Manage Certificates, + Apple
# Development) the Keychain knows each new build for the same app. Any other kind, one made
# at home too, has it ask again after every build.
me=$(security find-identity -v -p codesigning | sed -n 's/.*) \([0-9A-F]\{40\}\) "Apple Development.*/\1/p' | head -1)
if [ -n "$me" ]; then
    codesign --force --sign "$me" "$app"
    echo "Signed with your Apple Development certificate."
else
    codesign --force --sign - "$app"
    echo "No Apple Development certificate found, so the Keychain will ask again for this build."
fi
