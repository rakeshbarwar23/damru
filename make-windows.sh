#!/bin/sh
# Builds Damru for Windows, on a Mac or Linux:   sh make-windows.sh
# It needs mingw-w64 (brew install mingw-w64) and makes target/Damru-<version>-windows.zip.
set -e
cd "$(dirname "$0")"
command -v x86_64-w64-mingw32-gcc >/dev/null || { echo "First: brew install mingw-w64"; exit 1; }
triple=x86_64-pc-windows-gnu
rustup target add $triple
cargo build --release --target $triple
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The sign-in window's loader, which has to lie beside the program.
loader=$(find target/$triple/release/build "${CARGO_HOME:-$HOME/.cargo}/registry/src" -path '*x64/WebView2Loader.dll' 2>/dev/null | head -1)
[ -n "$loader" ] || { echo "WebView2Loader.dll wasn't found."; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/Damru"
cp target/$triple/release/damru.exe "$tmp/Damru/Damru.exe"
cp "$loader" LICENSE "$tmp/Damru/"
zip="$PWD/target/Damru-$version-windows.zip"
rm -f "$zip"
(cd "$tmp" && zip -qr "$zip" Damru)
echo "Made $zip"
