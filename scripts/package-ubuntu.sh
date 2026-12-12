#!/usr/bin/env bash
# Build one self-contained desktop .deb for Ubuntu 24.04. Run on Ubuntu with
# binutils, debian-archive-keyring and patchelf installed. Foreign-architecture builds work too.
# Usage: scripts/package-ubuntu.sh amd64|arm64 BINARIES OUTPUT
set -euo pipefail
umask 022
arch=${1:?expected amd64 or arm64}
case $arch in
  amd64) machine='Advanced Micro Devices X86-64' ;;
  arm64) machine=AArch64 ;;
  *) echo "Unsupported architecture: $arch" >&2; exit 2 ;;
esac
bin=$(cd "${2:?expected directory with the three Rust binaries}" && pwd)
mkdir -p "${3:?expected output directory}"
output=$(cd "$3" && pwd)
root=$(cd "$(dirname "$0")/.." && pwd)
assets="$root/packaging/desktop"
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' "$root/Cargo.toml")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
tmp=$(mktemp -d "$output/.budeul-ubuntu.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
keyring=/usr/share/keyrings/debian-archive-keyring.gpg
test -r "$keyring"
# Use isolated, signed apt indexes. Building a Budeul package must never change the
# host's apt sources, preferences or installed Chromium. Bookworm runs on Noble's glibc.
mkdir -p "$tmp"/{lists/partial,debs,upstream,empty}
touch "$tmp/status"
cat > "$tmp/debian.list" <<SOURCES
deb [arch=$arch signed-by=$keyring] https://deb.debian.org/debian bookworm main
deb [arch=$arch signed-by=$keyring] https://deb.debian.org/debian-security bookworm-security main
SOURCES
apt_options=(-o "APT::Architecture=$arch" -o "Dir::Etc::sourcelist=$tmp/debian.list"
  -o "Dir::Etc::sourceparts=$tmp/empty" -o "Dir::Etc::preferencesparts=$tmp/empty" -o Acquire::Languages=none
  -o 'Dir::Cache::pkgcache=' -o 'Dir::Cache::srcpkgcache='
  -o "Dir::State::status=$tmp/status" -o "Dir::State::lists=$tmp/lists")
apt-get "${apt_options[@]}" update
cd "$tmp/debs"
chromium_version=$(LC_ALL=C apt-cache "${apt_options[@]}" policy "chromium:$arch" | awk '$1 == "Candidate:" {print $2}')
apt-get "${apt_options[@]}" download "chromium:$arch=$chromium_version" "chromium-common:$arch=$chromium_version" \
  "chromium-l10n=$chromium_version" "libjpeg62-turbo:$arch" "libdav1d6:$arch"
stage="$tmp/budeul-browser"
lib="$stage/usr/lib/budeul-browser"
doc="$stage/usr/share/doc/budeul-browser"
mkdir -p "$doc"
for deb in ./*.deb; do
  dpkg-deb -x "$deb" "$tmp/upstream"
  pkg=$(dpkg-deb -f "$deb" Package)
  printf '%s %s %s\n' "$pkg" "$(dpkg-deb -f "$deb" Version)" "$(sha256sum "$deb" | cut -d' ' -f1)" >> "$doc/engine-packages"
done
mkdir -p "$lib"
mv "$tmp/upstream/usr/lib/chromium" "$lib/chromium"
engine="$lib/chromium"
# Only these Debian SONAMEs are absent on Noble. Resolve their private copies relative
# to Chromium, without changing the system dynamic linker or future child processes.
find "$tmp/upstream/usr/lib" \( -name 'libjpeg.so.62*' -o -name 'libdav1d.so.6*' \) -exec cp -a {} "$engine/" \;
for name in libjpeg.so.62 libdav1d.so.6; do test -f "$engine/$name"; done
# shellcheck disable=SC2016 # The dynamic loader expands this at runtime.
patchelf --set-rpath '$ORIGIN' "$engine/chromium"
for pkg in chromium chromium-common chromium-l10n libjpeg62-turbo libdav1d6; do
  cp -L "$tmp/upstream/usr/share/doc/$pkg/copyright" "$doc/$pkg.copyright"
done
for elf in "$bin"/{budeul-browser,budeul-browserd,budeul-browser-desktop} "$engine/chromium"; do
  if [[ $(LC_ALL=C readelf -h "$elf" | sed -n 's/^ *Machine: *//p') != "$machine" ]]; then
    echo "Expected $arch ELF: $elf" >&2
    exit 1
  fi
done
install -m755 "$bin"/{budeul-browser,budeul-browserd,budeul-browser-desktop} "$lib/"
install -m755 "$assets/linux.py" "$lib/linux.py"
install -m644 "$assets/workspace_ui.py" "$lib/workspace_ui.py"
install -m644 "$assets/ko.json" "$lib/ko.json"
install -Dm644 "$assets/ai.budeul.Browser.desktop" "$stage/usr/share/applications/ai.budeul.Browser.desktop"
install -Dm644 "$assets/icon.svg" "$stage/usr/share/icons/hicolor/scalable/apps/budeul-browser.svg"
install -Dm644 "$assets/debian/budeul-browser-chromium" "$stage/etc/apparmor.d/budeul-browser-chromium"
mkdir -p "$stage/usr/bin" "$stage/DEBIAN"
ln -s ../lib/budeul-browser/budeul-browser "$stage/usr/bin/budeul-browser"
install -m755 "$assets/debian/"{postinst,prerm} "$stage/DEBIAN/"
printf '/etc/apparmor.d/budeul-browser-chromium\n' > "$stage/DEBIAN/conffiles"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: budeul-browser
Version: $version
Architecture: $arch
Maintainer: Budeul AI <budeul-ai@users.noreply.github.com>
Section: web
Priority: optional
Depends: python3-gi, python3-gi-cairo, gir1.2-gdkpixbuf-2.0, gir1.2-gtk-3.0, librsvg2-common, apparmor, ca-certificates, xdg-utils, fonts-liberation,
 libasound2t64, libatk-bridge2.0-0t64, libatk1.0-0t64, libatspi2.0-0t64, libc6, libcairo2,
 libcups2t64, libdbus-1-3, libdouble-conversion3, libexpat1, libflac12t64, libfontconfig1,
 libfreetype6, libgbm1, libgcc-s1, libglib2.0-0t64, libharfbuzz-subset0, libharfbuzz0b,
 liblcms2-2, libminizip1t64, libnspr4, libnss3, libopenh264-7, libopenjp2-7, libopus0,
 libpango-1.0-0, libpulse0, libstdc++6, libudev1, libx11-6, libxcb1, libxcomposite1,
 libxdamage1, libxext6, libxfixes3, libxkbcommon0, libxnvctrl0, libxrandr2, libzstd1, zlib1g
Recommends: fonts-noto-cjk, fonts-noto-color-emoji
Description: budeul Browser desktop application and local agent CLI
 Browse in a single workspace window with separate profiles and local agent control.
CONTROL
# gzip keeps this stage short on release runners and apt can install it directly.
dpkg-deb -Zgzip -z2 --root-owner-group --build "$stage" "$tmp/budeul-browser.deb"
mv "$tmp/budeul-browser.deb" "$output/budeul-browser-desktop-ubuntu-$arch.deb"
