#!/usr/bin/env bash
# Serves the fixture site (qa/fixtures/site/, qa/fixtures/server) inside a running budeul-browser
# container, as nobody, so the browser's user still runs nothing but the daemon and Chromium.
# Inside the container ORIGIN_A is http://127.0.0.1:18080 and ORIGIN_B http://localhost:18081;
# neither is published to the host. The daemon refuses loopback addresses unless the container
# runs with BUDEUL_BROWSER_ALLOW_LOOPBACK=1 (run.sh --allow-loopback). The server's log is
# /tmp/budeul-browser-fixture.log in the container.
#
#   scripts/fixture.sh [CONTAINER]             build, copy in and (re)start; default budeul-browser-dev
#   scripts/fixture.sh --no-build [CONTAINER]  copy in the binary already built and (re)start
#   scripts/fixture.sh --restart [CONTAINER]   restart the copy already in the container, for
#                                              example after the container restarted
#   scripts/fixture.sh --stop [CONTAINER]      stop it
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

container=budeul-browser-dev
mode=build
for arg in "$@"; do
  case "$arg" in
    --no-build) mode=copy ;;
    --restart) mode=restart ;;
    --stop) mode=stop ;;
    -*) die "unknown option $arg" ;;
    *) container="$arg" ;;
  esac
done
dir=/tmp/budeul-browser-fixture
log=/tmp/budeul-browser-fixture.log

# Stops a running copy. Its comm is "budeul-browser-", the first 15 characters of its name (the
# daemon's is "budeul-browserd"); the image has no pkill.
podman exec --user root "$container" sh -c '
  for p in /proc/[0-9]*; do
    [ "$(cat "$p/comm" 2>/dev/null)" = budeul-browser- ] && kill "${p#/proc/}"
  done; true'
[ "$mode" != stop ] || exit 0

if [ "$mode" != restart ]; then
  target="$(musl_target "$(local_arch)")"
  if [ "$mode" = build ]; then
    (cd "$root" && cargo build --release --locked --target "$target" -p nb-fixture)
  fi
  podman exec --user root "$container" sh -c "rm -rf $dir && mkdir -p $dir"
  podman cp "$target_dir/$target/release/budeul-browser-fixture" "$container:$dir/"
  podman cp "$root/qa/fixtures/site" "$container:$dir/site"
fi

podman exec --detach --user "$agent_user" "$container" sh -c \
  "exec $dir/budeul-browser-fixture --root $dir/site >$log 2>&1" >/dev/null
for _ in $(seq 100); do
  if podman exec --user "$agent_user" "$container" \
    bash -c ': </dev/tcp/127.0.0.1/18080 && : </dev/tcp/127.0.0.1/18081' 2>/dev/null; then
    echo "fixture site served in $container: ORIGIN_A http://127.0.0.1:18080, ORIGIN_B http://localhost:18081"
    exit 0
  fi
  sleep 0.05
done
podman exec --user "$agent_user" "$container" cat "$log" >&2 || true
die "the fixture server did not start in $container"
