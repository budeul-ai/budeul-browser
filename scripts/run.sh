#!/usr/bin/env bash
# Runs localhost/budeul-browser:dev as the container budeul-browser-dev, with the browser
# profile on the volume budeul-browser-dev-data and the API on 127.0.0.1:17310.
#
# Development tokens are generated once into .dev-tokens.env (mode 600, git-ignored). The
# daemon reads them from podman secrets mounted as files only its own user can read; they are
# never printed and never in a command line. Use them like this:
#   sed -n 's/^BUDEUL_BROWSER_CONTROL_TOKEN=/Authorization: Bearer /p' .dev-tokens.env |
#     curl -H @- http://127.0.0.1:17310/v1/info
# or, inside the container, the CLI on the sockets, which needs no token:
#   podman exec budeul-browser-dev budeul-browser info          # control calls: the daemon's user
#   podman exec --user 65534:65534 budeul-browser-dev budeul-browser snapshot   # tools: nobody
#
#   scripts/run.sh              start (or replace) the container
#   scripts/run.sh --dev-cdp    also serve POST /v1/dev/cdp, raw CDP for development
#   scripts/run.sh --allow-loopback  let goto and tab new open the container's own loopback, as
#                               the fixture site needs (fixture.sh); private addresses stay
#                               refused whatever the settings
#   scripts/run.sh --stop       remove the container and its token secrets; the volume and
#                               .dev-tokens.env stay
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

container=budeul-browser-dev
tokens="$root/.dev-tokens.env"
settings=()
stop=0
for arg in "$@"; do
  case "$arg" in
    --dev-cdp) settings+=(--env BUDEUL_BROWSER_DEV_CDP=1) ;;
    --allow-loopback) settings+=(--env BUDEUL_BROWSER_ALLOW_LOOPBACK=1) ;;
    --stop) stop=1 ;;
    *) die "unknown option $arg" ;;
  esac
done

if [ "$stop" = 0 ]; then
  [ -f "$tokens" ] || write_tokens "$tokens"
  chmod 600 "$tokens"
  # Old checkouts may still have a token file with different key names. Check the
  # same two lines common.sh will read before replacing a working development session.
  LC_ALL=C awk '
    sub(/^BUDEUL_BROWSER_AGENT_TOKEN=/, "") { agent=$0; agents++; next }
    sub(/^BUDEUL_BROWSER_CONTROL_TOKEN=/, "") { control=$0; controls++ }
    END {
      exit !(agents == 1 && controls == 1 && length(agent) >= 32 && length(control) >= 32 &&
             agent !~ /[[:space:]]/ && control !~ /[[:space:]]/ && ("x" agent) != ("x" control))
    }
  ' "$tokens" || die "check BUDEUL_BROWSER_AGENT_TOKEN and BUDEUL_BROWSER_CONTROL_TOKEN in .dev-tokens.env (see README.md)"
fi

podman rm --force --time 30 "$container" >/dev/null 2>&1 || true
remove_token_secrets "$container"
[ "$stop" = 0 ] || exit 0

token_secrets "$container" "$tokens"
podman run --detach --name "$container" "${token_args[@]}" ${settings[@]+"${settings[@]}"} \
  --volume budeul-browser-dev-data:/data --publish 127.0.0.1:17310:7310 \
  "$(image_for "$(local_arch)")" >/dev/null
echo "started $container on http://127.0.0.1:17310 (tokens in $tokens)"
