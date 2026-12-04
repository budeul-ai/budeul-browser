#!/usr/bin/env bash
# The end-to-end tests (crates/nb-e2e). Runs the image as nodeul-browser-e2e on 127.0.0.1:17312
# with the profile on the volume nodeul-browser-e2e-data and NODEUL_BROWSER_ALLOW_LOOPBACK=1,
# serves the fixture site in it (fixture.sh), then runs the tests on the host against the
# daemon's HTTP API, one at a time. Two phases, each on a fresh container and volume:
#
#   main      the defaults (every guard category asks): tests/e2e/ and then tests/restart.rs
#   settings  NODEUL_BROWSER_GUARD_DESTRUCTIVE=deny, NODEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost,
#             NODEUL_BROWSER_HELP_TIMEOUT=15, NODEUL_BROWSER_CONTROL_IDLE=20 and
#             NODEUL_BROWSER_APPROVAL_TTL=10: tests/settings.rs (about 2 min)
#
# The container, the volume and the token secrets are always removed afterwards. Exits 0 when
# every case passed.
#
#   scripts/e2e.sh                     build the binaries (with the fixture server) and the image
#   scripts/e2e.sh --no-build          test the binaries and localhost/nodeul-browser:dev as they are
#   scripts/e2e.sh [--no-build] NAME…  run only the cases whose names contain a NAME; a test file
#                                      with no such case is skipped, and so is a phase with none
#
# The tokens are written to a private temporary directory. The daemon reads them from podman
# secrets mounted for its own user only, the tests from that file; they are never printed.
#
# NODEUL_BROWSER_E2E_NAME (nodeul-browser-*) and NODEUL_BROWSER_E2E_PORT (173xx) give the
# container, and with it the volume and the secrets, another name and port, and
# NODEUL_BROWSER_IMAGE_TAG another image tag, so a copy of the tree can be tested beside this one.
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

container="${NODEUL_BROWSER_E2E_NAME:-nodeul-browser-e2e}"
port="${NODEUL_BROWSER_E2E_PORT:-17312}"
case "$container" in nodeul-browser-*) ;; *) die "NODEUL_BROWSER_E2E_NAME must begin with nodeul-browser-" ;; esac
case "$port" in 173[0-9][0-9]) ;; *) die "NODEUL_BROWSER_E2E_PORT must be a port from 17300 to 17399" ;; esac
volume="$container-data"
build=1
names=()
for arg in "$@"; do
  case "$arg" in
    --no-build) build=0 ;;
    -*) die "unknown option $arg" ;;
    *) names+=("$arg") ;;
  esac
done
if [ "$build" = 1 ]; then
  "$root/scripts/build.sh" --fixture
  "$root/scripts/image.sh" --no-build
fi

remove() {
  podman rm --force --time 0 "$container" >/dev/null 2>&1 || true
  podman volume rm --force "$volume" >/dev/null 2>&1 || true
}
remove
work="$(umask 077 && mktemp -d)"
trap 'remove; remove_token_secrets "$container"; rm -rf "$work"' EXIT
write_tokens "$work/tokens.env"
token_secrets "$container" "$work/tokens.env"

# start [ENV ARGS…]: a fresh container and volume with the fixture server, ready.
start() {
  remove
  podman run --detach --name "$container" "${token_args[@]}" \
    --env NODEUL_BROWSER_ALLOW_LOOPBACK=1 "$@" --volume "$volume:/data" \
    --publish "127.0.0.1:$port:7310" "$(image_for "$(local_arch)")" >/dev/null
  "$root/scripts/fixture.sh" --no-build "$container" >/dev/null
  if ! curl -sf -o /dev/null --retry 60 --retry-delay 1 --retry-all-errors \
    "http://127.0.0.1:$port/readyz"; then
    podman logs --tail 50 "$container" >&2 || true
    die "the daemon in $container was not ready within 60 s"
  fi
}

# picked TEST: how many cases of a test file the NAMEs pick (all of them without a NAME).
picked() {
  local list
  list="$(cargo test -q -p nb-e2e --test "$1" -- --ignored --list ${names[@]+"${names[@]}"})" ||
    die "the cases of tests/$1 could not be listed"
  grep -c ': test$' <<<"$list" || true
}

# run TEST: the cases of one test file; a failure is noted with the daemon's log.
status=0
run() {
  NODEUL_BROWSER_E2E_PHASE="$phase" cargo test -p nb-e2e --test "$1" -- --ignored \
    --test-threads=1 --show-output ${names[@]+"${names[@]}"} && return
  status=1
  echo "--- last lines of the daemon's log ($container, phase $phase)" >&2
  podman logs --tail 80 "$container" >&2 || true
  echo "--- last lines of the fixture server's log" >&2
  podman exec --user "$agent_user" "$container" tail -n 40 /tmp/nodeul-browser-fixture.log >&2 || true
}

export NODEUL_BROWSER_E2E_URL="127.0.0.1:$port"
export NODEUL_BROWSER_E2E_TOKENS="$work/tokens.env"
export NODEUL_BROWSER_E2E_CONTAINER="$container"
cd "$root"
main=()
for test in e2e restart; do
  [ "$(picked "$test")" = 0 ] || main+=("$test")
done
settings="$(picked settings)"
[ "${#main[@]}" != 0 ] || [ "$settings" != 0 ] || die "no case matches ${names[*]}"

phase=main
if [ "${#main[@]}" != 0 ]; then
  start
  for test in "${main[@]}"; do run "$test"; done
fi
phase=settings
if [ "$settings" != 0 ]; then
  start --env NODEUL_BROWSER_GUARD_DESTRUCTIVE=deny --env NODEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost \
    --env NODEUL_BROWSER_HELP_TIMEOUT=15 --env NODEUL_BROWSER_CONTROL_IDLE=20 \
    --env NODEUL_BROWSER_APPROVAL_TTL=10
  run settings
fi
exit "$status"
