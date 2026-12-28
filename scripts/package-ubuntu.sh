#!/usr/bin/env bash
# Create a self-contained Ubuntu 24.04 .deb with the verified Electron runtime.
# Build dependencies: binutils, dpkg, unzip, Python 3, curl and CA certificates.
# The binaries are inspected, never run, so cross-packaging works on either CPU.
# Usage: scripts/package-ubuntu.sh amd64|arm64 BINARIES OUTPUT
set -euo pipefail
umask 022
arch=${1:?expected amd64 or arm64}
case $arch in
  amd64) machine='Advanced Micro Devices X86-64'; linux_platform=linux-x64 ;;
  arm64) machine=AArch64; linux_platform=linux-arm64 ;;
  *) echo "Unsupported architecture: $arch" >&2; exit 2 ;;
esac
bin=$(cd "${2:?expected directory with the three Rust binaries}" && pwd)
mkdir -p "${3:?expected output directory}"
output=$(cd "$3" && pwd)
root=$(cd "$(dirname "$0")/.." && pwd)
assets="$root/packaging/desktop"
# shellcheck source=electron.sh
source "$root/scripts/electron.sh"
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' "$root/Cargo.toml")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
check_arch() {
  local elf
  for elf in "$@"; do
    if [[ $(LC_ALL=C readelf -h "$elf" | sed -n 's/^ *Machine: *//p') != "$machine" ]]; then
      echo "Expected $arch ELF: $elf" >&2
      exit 1
    fi
  done
}
binaries=("$bin"/{budeul-browser,budeul-browserd,budeul-browser-desktop})
check_arch "${binaries[@]}"
archive=$(electron_archive "$linux_platform")
tmp=$(mktemp -d "$output/.budeul-ubuntu.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
stage="$tmp/budeul-browser"
lib="$stage/usr/lib/budeul-browser"
runtime="$lib/runtime"
doc="$stage/usr/share/doc/budeul-browser"
mkdir -p "$runtime" "$doc" "$stage/usr/bin" "$stage/DEBIAN"

# Chromium uses the user-namespace sandbox allowed for the packaged executable
# by AppArmor. Do not install a legacy setuid helper or Electron's default app.
unzip -q "$archive" -d "$runtime"
rm "$runtime/chrome-sandbox" "$runtime/resources/default_app.asar"
mv "$runtime/electron" "$runtime/budeul-engine"
check_arch "$runtime"/{budeul-engine,chrome_crashpad_handler,lib*.so*}
harden_electron "$runtime/budeul-engine"
install_electron_app "$assets" "$runtime/resources/app" "$version"
install -m644 "$assets/debian/x11-start.py" "$runtime/resources/app/"
mv "$runtime/LICENSE" "$doc/LICENSE.electron"
mv "$runtime/LICENSES.chromium.html" "$doc/"
digest=$(sha256sum <"$archive")
printf '%s  %s\n' "${digest%% *}" "${archive##*/}" > "$doc/engine-packages"

# The package manager owns all runtime code. Only the engine and crash handler
# need execution permission inside runtime/, including on an unprivileged build.
if [[ -n $(find "$runtime" ! -type d ! -type f -print -quit) ]]; then
  echo 'The packaged runtime may contain only regular files and directories' >&2
  exit 1
fi
find "$runtime" -type d -exec chmod 0755 {} +
find "$runtime" -type f -exec chmod 0644 {} +
chmod 0755 "$runtime/budeul-engine" "$runtime/chrome_crashpad_handler"
install -m755 "${binaries[@]}" "$lib/"
ln -s ../lib/budeul-browser/budeul-browser "$stage/usr/bin/budeul-browser"
install -Dm644 "$assets/ai.budeul.Browser.desktop" "$stage/usr/share/applications/ai.budeul.Browser.desktop"
install -Dm644 "$assets/icon.svg" "$stage/usr/share/icons/hicolor/scalable/apps/budeul-browser.svg"
install -Dm644 "$assets/debian/budeul-browser-chromium" "$stage/etc/apparmor.d/budeul-browser-chromium"
install -m755 "$assets/debian/"{postinst,prerm} "$stage/DEBIAN/"
printf '/etc/apparmor.d/budeul-browser-chromium\n' > "$stage/DEBIAN/conffiles"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: budeul-browser
Version: $version
Architecture: $arch
Maintainer: Budeul AI <budeul-ai@users.noreply.github.com>
Section: web
Priority: optional
Depends: apparmor, ca-certificates, curl, git, openssh-client, xdg-utils, python3-xlib, fonts-liberation, librsvg2-common,
 libasound2t64, libatk-bridge2.0-0t64, libatk1.0-0t64, libatspi2.0-0t64, libc6,
 libcairo2, libcups2t64, libdbus-1-3, libdrm2, libexpat1, libgbm1, libgcc-s1,
 libglib2.0-0t64, libgtk-3-0t64, libnspr4, libnss3, libpango-1.0-0, libsecret-1-0,
 libudev1, libx11-6, libxcb1, libxcomposite1, libxdamage1, libxext6, libxfixes3,
 libxkbcommon0, libxrandr2
Recommends: fonts-noto-cjk, fonts-noto-color-emoji
Description: budeul Browser desktop application and local agent CLI
 Browse in a single workspace window with separate profiles and local agent control.
CONTROL
# Build in a private staging directory. Only replace a previous archive after success.
dpkg-deb -Zgzip -z2 --root-owner-group --build "$stage" "$tmp/budeul-browser.deb"
mv "$tmp/budeul-browser.deb" "$output/budeul-browser-desktop-ubuntu-$arch.deb"
