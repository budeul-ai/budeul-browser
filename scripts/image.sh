#!/usr/bin/env bash
# Builds the container image from image/ and the binaries of build.sh.
#
#   scripts/image.sh                localhost/budeul-browser:dev for the local architecture
#   scripts/image.sh --amd64        localhost/budeul-browser:dev-amd64 (needs amd64 emulation in podman)
#   scripts/image.sh --no-build     uses the binaries already built
#
# The image the tag named before is removed when it has no tag left; podman itself refuses
# while a container uses it. Nothing else is removed; no prune.
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

arch=""
build=1
for arg in "$@"; do
  case "$arg" in
    --amd64) arch=amd64 ;;
    --no-build) build=0 ;;
    *) die "unknown option $arg" ;;
  esac
done
[ "$build" = 0 ] || "$root/scripts/build.sh" ${arch:+--$arch}
arch="${arch:-$(local_arch)}"
bin="$target_dir/$(musl_target "$arch")/release"
image="$(image_for "$arch")"

context="$(mktemp -d)"
trap 'rm -rf "$context"' EXIT
cp "$root/image/Containerfile" "$root/image/chromium-policy.json" "$root/image/openbox.xml" "$context/"
mkdir "$context/bin"
cp "$bin/budeul-browserd" "$bin/budeul-browser" "$context/bin/"

previous="$(podman image inspect --format '{{.Id}}' "$image" 2>/dev/null || true)"
podman build --platform "linux/$arch" --tag "$image" --file "$context/Containerfile" "$context"
podman image ls --format '{{.Repository}}:{{.Tag}} {{.Size}}' "$image"
if [ -n "$previous" ] && [ "$(podman image inspect --format '{{len .RepoTags}}' "$previous")" = 0 ]; then
  podman image rm "$previous" >/dev/null 2>&1 || echo "kept the image named before: a container uses it"
fi
