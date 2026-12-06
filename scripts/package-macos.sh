#!/usr/bin/env bash
# Package the native arm64 desktop app in OUTPUT, preserving Chromium's framework symlinks.
# Usage: scripts/package-macos.sh BINARIES OUTPUT
set -euo pipefail
umask 022
root=$(cd "$(dirname "$0")/.." && pwd)
bin=$(cd "${1:?expected directory with the three Rust binaries}" && pwd)
mkdir -p "${2:?expected output directory}"
output=$(cd "$2" && pwd)
assets="$root/packaging/desktop"
version=$("$bin/nodeul-browser" --version)
version=${version#nodeul-browser }
revision=1763622
sha256=1a081eaeee38463abedbd4e0b7ce7e57930acb5e5d01b2a5fc9d07e8788d1c45
cache="${CARGO_TARGET_DIR:-$root/target}/desktop-cache"
mkdir -p "$cache"
tmp=$(mktemp -d "$output/.nodeul-macos.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
archive="$cache/chrome-mac-$revision.zip"
verify_engine() {
  printf '%s  %s\n' "$sha256" "$1" | shasum -a 256 --check --status
}
if [[ ! -f $archive ]] || ! verify_engine "$archive"; then
  curl --fail --location --retry 3 "https://storage.googleapis.com/chromium-browser-snapshots/Mac_Arm/$revision/chrome-mac.zip" -o "$tmp/engine.zip"
  verify_engine "$tmp/engine.zip" || { echo 'Downloaded Chromium archive failed SHA-256 verification' >&2; exit 1; }
  mv "$tmp/engine.zip" "$archive"
fi
ditto -x -k "$archive" "$tmp/engine"
app="$tmp/Nodeul Browser.app"
contents="$app/Contents"
mkdir -p "$contents"/{MacOS,Helpers,Resources}
mv "$tmp/engine/chrome-mac/Chromium.app" "$contents/Helpers/"
# Chromium owns the browser windows; Nodeul owns the Dock entry for all profiles.
engine="$contents/Helpers/Chromium.app/Contents"
framework="$engine/Frameworks/Chromium Framework.framework/Versions/Current"
# LSUIElement is reserved by Chromium for its renderer/utility helper layout.
# Start without a Dock tile, then allow normal windows as an AppKit accessory.
plutil -replace LSBackgroundOnly -bool true "$engine/Info.plist"
clang -arch arm64 -mmacosx-version-min=13.0 -Os -fobjc-arc "$assets/chromium_main.m" \
  "$framework/Libraries/libaperitif.dylib" "$framework/Chromium Framework" \
  -framework AppKit -o "$engine/MacOS/Chromium"
install -m755 "$bin"/{nodeul-browser,nodeul-browserd,nodeul-browser-desktop} "$contents/MacOS/"
swiftc -O -target arm64-apple-macos13.0 -framework AppKit "$assets/macos.swift" -o "$contents/MacOS/NodeulBrowser"
for program in "$contents"/MacOS/* "$contents/Helpers/Chromium.app/Contents/MacOS/Chromium"; do
  lipo -verify_arch arm64 "$program"
done
cp "$assets/Info.plist" "$contents/"
plutil -replace CFBundleVersion -string "$version" "$contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$contents/Info.plist"
cp "$assets/Chromium-LICENSE" "$contents/Resources/"
iconset="$tmp/NodeulBrowser.iconset"
mkdir "$iconset"
sips -s format png "$assets/icon.svg" --out "$tmp/icon.png" >/dev/null
for side in 16 32 128 256 512; do
  sips -z "$side" "$side" "$tmp/icon.png" --out "$iconset/icon_${side}x${side}.png" >/dev/null
  sips -z "$((side * 2))" "$((side * 2))" "$tmp/icon.png" --out "$iconset/icon_${side}x${side}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/NodeulBrowser.icns"
# Upstream snapshots have linker signatures. Seal all nested code and the outer bundle.
codesign --force --deep --sign - --preserve-metadata=entitlements "$contents/Helpers/Chromium.app"
for program in "$contents"/MacOS/nodeul-browser*; do codesign --force --sign - "$program"; done
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent --norsrc "$app" "$tmp/NodeulBrowser.zip"
mv "$tmp/NodeulBrowser.zip" "$output/nodeul-browser-desktop-macos-arm64.zip"
