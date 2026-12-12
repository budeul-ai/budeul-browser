#!/usr/bin/env bash
# Opens the live view of a running container (budeul-browser-dev by default) in this Mac's
# default browser with a new live token, so that a person can watch, or take the browser and
# sign in. The token is never printed, never in a command line and never in a file that
# outlives the opening: the CLI in the container prints it into this script's memory, the
# script writes a private page (mode 600 in a private directory) that sends the browser on to
# /live/#token=..., opens that page and removes it 30 s later. The viewer page then takes the
# token out of the address.
#
#   scripts/live.sh                    a controller link (take, hand back) for one hour
#   scripts/live.sh viewer             a link that only watches
#   scripts/live.sh controller --label 김철수 --ttl 600   flags go on to `budeul-browser live-token`
#
# BUDEUL_BROWSER_LIVE_NAME names another container (budeul-browser-*); its port 7310 must be
# published on 127.0.0.1:173xx. The token opens new connections until its time is up; a
# connection that holds the browser stays until it hands back. To end it early:
#   podman exec budeul-browser-dev budeul-browser live-token revoke ID   (ID as printed)
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

container="${BUDEUL_BROWSER_LIVE_NAME:-budeul-browser-dev}"
case "$container" in
  budeul-browser-*) ;;
  *) die "BUDEUL_BROWSER_LIVE_NAME must begin with budeul-browser-" ;;
esac
address="$(podman port "$container" 7310/tcp | sed -n 1p)"
case "$address" in
  127.0.0.1:173[0-9][0-9]) ;;
  *) die "$container does not publish its port 7310 on 127.0.0.1:173xx" ;;
esac
role=controller
case "${1:-}" in
  viewer | controller) role="$1" && shift ;;
esac
case " $* " in *" --label "*) ;; *) set -- "$@" --label owner ;; esac
case " $* " in *" --ttl "*) ;; *) set -- "$@" --ttl 3600 ;; esac

dir="$(umask 077 && mktemp -d "${TMPDIR:-/tmp}/budeul-browser-live.XXXXXX")"
# As the image's user, the daemon's, which may use control.sock. stdout is the token alone; the
# details (id, role, label, until when) go to stderr, the terminal.
if ! token="$(podman exec "$container" budeul-browser live-token "$role" "$@")" ||
  [ "${#token}" != 64 ] || [ -n "${token//[0-9a-f]/}" ]; then
  unset token
  rm -rf "$dir"
  die "no live token was made"
fi
# printf is a shell builtin: the token is in no process's command line.
(
  umask 077
  printf '<!DOCTYPE html>\n<meta charset="utf-8"><meta name="referrer" content="no-referrer">
<title>budeul-browser live view</title>
<script>location.replace("http://%s/live/#token=%s");</script>\n' "$address" "$token" \
    >"$dir/open-live-view.html"
)
unset token
open "$dir/open-live-view.html" || {
  rm -rf "$dir"
  die "could not open the page"
}
# Long enough for a browser that has to start first; the page is gone afterwards.
(sleep 30 && rm -rf "$dir") >/dev/null 2>&1 &
echo "the live view of $container opens in your browser ($role)"
