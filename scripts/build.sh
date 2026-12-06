#!/usr/bin/env bash
# Cross-compiles the static release binaries for the Linux the containers run on.
#
#   scripts/build.sh              nodeul-browserd and nodeul-browser for the local podman machine
#   scripts/build.sh --amd64      the same for linux/amd64 (production nodes)
#   scripts/build.sh --arm64      the same for linux/arm64 without querying podman
#   scripts/build.sh --fixture    also nodeul-browser-fixture, the test-only fixture server; the
#                                 product image never contains it (image.sh copies only the two)
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

arch=""
binaries=(nodeul-browserd nodeul-browser)
packages=(-p nb-daemon -p nb-cli)
for arg in "$@"; do
  case "$arg" in
    --amd64 | --arm64) arch="${arg#--}" ;;
    --fixture)
      binaries+=(nodeul-browser-fixture)
      packages+=(-p nb-fixture)
      ;;
    *) die "unknown option $arg" ;;
  esac
done
target="$(musl_target "${arch:-$(local_arch)}")"
# rustup picks the toolchain of rust-toolchain.toml from the working directory.
cd "$root"
cargo build --release --locked --target "$target" "${packages[@]}"
cd "$target_dir/$target/release"
ls -l "${binaries[@]}"
