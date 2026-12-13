#!/usr/bin/env bash
# Package the native arm64 desktop app in OUTPUT, preserving Electron's framework symlinks.
# Usage: scripts/package-macos.sh BINARIES OUTPUT
set -euo pipefail
umask 022
root=$(cd "$(dirname "$0")/.." && pwd)
bin=$(cd "${1:?expected directory with the three Rust binaries}" && pwd)
mkdir -p "${2:?expected output directory}"
output=$(cd "$2" && pwd)
assets="$root/packaging/desktop"
# shellcheck source=electron.sh
source "$root/scripts/electron.sh"
version=$("$bin/budeul-browser" --version)
version=${version#budeul-browser }
archive=$(electron_archive darwin-arm64)
tmp=$(mktemp -d "$output/.budeul-macos.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
ditto -x -k "$archive" "$tmp/engine"
app="$tmp/Budeul Browser.app"
mv "$tmp/engine/Electron.app" "$app"
contents="$app/Contents"
resources="$contents/Resources"
frameworks="$contents/Frameworks"
engine="$frameworks/Electron Framework.framework/Versions/Current"
harden_electron "$engine/Electron Framework"

mv "$contents/MacOS/Electron" "$contents/MacOS/BudeulBrowser"
install -m755 "$bin"/{budeul-browser,budeul-browserd,budeul-browser-desktop} "$contents/MacOS/"
install -m644 "$assets/Info.plist" "$contents/"
plutil -replace CFBundleVersion -string "$version" "$contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$contents/Info.plist"

# Electron looks for the exact CFBundleName followed by the corresponding helper
# suffix. Retain LSUIElement and the original renderer/GPU/plugin process layout.
name=$(plutil -extract CFBundleName raw "$contents/Info.plist")
identifier=$(plutil -extract CFBundleIdentifier raw "$contents/Info.plist")
for suffix in '' ' (Renderer)' ' (GPU)' ' (Plugin)'; do
  old="Electron Helper$suffix"
  new="$name Helper$suffix"
  helper="$frameworks/$new.app"
  mv "$frameworks/$old.app" "$helper"
  mv "$helper/Contents/MacOS/$old" "$helper/Contents/MacOS/$new"
  plist="$helper/Contents/Info.plist"
  role=$(printf '%s' "$suffix" | tr -d ' ()' | tr '[:upper:]' '[:lower:]')
  plutil -replace CFBundleIdentifier -string "$identifier.helper${role:+.$role}" "$plist"
  plutil -replace CFBundleName -string "$new" "$plist"
  plutil -insert CFBundleDisplayName -string "$new" "$plist"
  plutil -insert CFBundleExecutable -string "$new" "$plist"
  plutil -insert CFBundleVersion -string "$version" "$plist"
  plutil -insert CFBundleShortVersionString -string "$version" "$plist"
done

# Ship only the local shell. Do not leave the upstream default application as a fallback.
mv "$resources/default_app.asar" "$resources/electron.icns" "$tmp/engine/"
install_electron_app "$assets" "$resources/app"
install -m644 "$tmp/engine/LICENSE" "$resources/Electron-LICENSE"
install -m644 "$tmp/engine/LICENSES.chromium.html" "$resources/"
iconset="$tmp/BudeulBrowser.iconset"
mkdir "$iconset"
sips -s format png "$assets/icon.svg" --out "$tmp/icon.png" >/dev/null
for side in 16 32 128 256 512; do
  sips -z "$side" "$side" "$tmp/icon.png" --out "$iconset/icon_${side}x${side}.png" >/dev/null
  sips -z "$((side * 2))" "$((side * 2))" "$tmp/icon.png" --out "$iconset/icon_${side}x${side}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/BudeulBrowser.icns"
install -m644 "$iconset/icon_16x16.png" "$resources/status.png"
install -m644 "$iconset/icon_16x16@2x.png" "$resources/status@2x.png"
# Sign from the inside out. --deep is for verification, not for applying one set
# of entitlements to every process. This package uses ad-hoc signatures.
for program in "$contents"/MacOS/* "$frameworks"/*.app/Contents/MacOS/*; do
  lipo "$program" -verify_arch arm64
done
for program in "$engine"/Libraries/*.dylib "$engine"/Helpers/* \
    "$frameworks/Squirrel.framework/Resources/ShipIt" "$contents"/MacOS/budeul-browser*; do
  codesign --force --sign - "$program"
done
for nested in "$frameworks"/*.framework "$frameworks"/*.app; do
  codesign --force --sign - "$nested"
done
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent --norsrc "$app" "$tmp/BudeulBrowser.zip"
mv "$tmp/BudeulBrowser.zip" "$output/budeul-browser-desktop-macos-arm64.zip"
