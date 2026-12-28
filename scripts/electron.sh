# shellcheck shell=bash
# Shared by the macOS and Ubuntu packagers. Keep the official release checksums
# alongside the version, independent of both the download and any local cache.
# https://github.com/electron/electron/releases/download/v45.7.0/SHASUMS256.txt

electron_archive() (
  set -euo pipefail
  local version=45.7.0 platform=${1:?expected Electron platform} sha256
  case "$platform" in
    darwin-arm64) sha256=6ccded869a1211225ae94258a0988429fe02aedbdafd979e09fb91c9445a01b3 ;;
    linux-arm64) sha256=34f0aa414768e9703a00dc64fcd9e318ed4a65fa182e4ccac5e6b2e86c1121a8 ;;
    linux-x64) sha256=12d485d751fd7b301898d7186704f8826e639d9d246be12edc7f3bb0090e768d ;;
    *) echo "Unsupported Electron platform: $platform" >&2; exit 2 ;;
  esac
  local repo cache name archive
  repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
  cache=${BUDEUL_BROWSER_ELECTRON_CACHE:-${CARGO_TARGET_DIR:-$repo/target}/desktop-cache}
  mkdir -p "$cache"
  name="electron-v$version-$platform.zip"
  archive="$(cd "$cache" && pwd)/$name"
  verify_archive() {
    local digest
    if command -v sha256sum >/dev/null 2>&1; then
      digest=$(sha256sum <"$1") || return 1
    else
      digest=$(shasum -a 256 <"$1") || return 1
    fi
    [[ ${digest%% *} == "$sha256" ]]
  }
  if [[ ! -f $archive ]] || ! verify_archive "$archive"; then
    download=$(mktemp "$cache/.$name.XXXXXXXX")
    trap 'rm -f "$download"' EXIT
    curl --fail --location --retry 3 --output "$download" \
      "https://github.com/electron/electron/releases/download/v$version/$name"
    verify_archive "$download" || { echo "SHA-256 mismatch for $name" >&2; exit 1; }
    mv "$download" "$archive"
  fi
  printf '%s\n' "$archive"
)

install_electron_app() {
  local assets=${1:?expected desktop assets} dest=${2:?expected resources/app} release=${3:?expected app version}
  [[ $release =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Invalid desktop version' >&2; return 1; }
  [[ -s $assets/app/package.json && -s $assets/app/main.js ]] || {
    echo 'The desktop application needs package.json and main.js' >&2
    return 1
  }
  mkdir -p "$dest"
  cp -R "$assets/app/." "$dest/"
  # Keep the app's version independent of the pinned Electron runtime.
  python3 -IB - "$dest/package.json" "$release" <<'PY'
import json
from pathlib import Path
import sys

path = Path(sys.argv[1])
app = json.loads(path.read_text(encoding="utf-8"))
app["version"] = sys.argv[2]
path.write_text(json.dumps(app, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
PY
  install -m644 "$assets/ko.json" "$assets/icon.svg" "$assets/icon-32.png" "$dest/"
}

# Apply Electron's documented v1 fuses to the staged copy before signing.
# https://github.com/electron/electron/blob/v45.7.0/build/fuses/fuses.json5
# Fail on any unexpected wire layout so upgrades require an explicit review.
harden_electron() {
  python3 -I - "${1:?expected staged Electron runtime}" <<'PY'
import mmap
import sys

sentinel = b"dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX"
original = b"101100011"
with open(sys.argv[1], "r+b") as binary, mmap.mmap(binary.fileno(), 0) as data:
    offset = data.find(sentinel)
    if offset < 0 or data.find(sentinel, offset + 1) >= 0:
        sys.exit("Expected a single Electron fuse wire")
    start = offset + len(sentinel)
    end = start + 2 + len(original)
    if data[start:end] != bytes([1, len(original)]) + original:
        sys.exit("Unexpected Electron fuse version, length or defaults")
    # RunAsNode, EnableNodeOptionsEnvironmentVariable, EnableNodeCliInspectArguments
    for index in (0, 2, 3):
        data[start + 2 + index] = ord("0")
    data.flush()
    if data[start + 2:end] != b"000000011":
        sys.exit("Electron fuse verification failed")
PY
}
