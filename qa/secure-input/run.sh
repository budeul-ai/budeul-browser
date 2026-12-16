#!/usr/bin/env bash
# Sign-ins from a chat, against a container of the local release image.
#
#   qa/secure-input/run.sh [--no-build] [NAME…]   the end-to-end check, on the fixture site only
#   qa/secure-input/run.sh [--no-build] --try URL
#       a chat page for a person to sign in to a real site themselves, until Ctrl-C. The sites
#       are those of rules/sites.json; BUDEUL_BROWSER_SECURE_INPUT_RULES names another file
#
# Everything is on 127.0.0.1: the service on 17330, the input area on 17331 and the chat on
# 17332 (BUDEUL_BROWSER_SECURE_INPUT_PORT gives another first port, 173xx). The container, its
# volume with the browser profile, and the tokens are removed at the end: a sign-in made here
# does not outlive the run. BUDEUL_BROWSER_IMAGE_TAG names the image. Needs podman, openssl,
# Node.js, and Chrome or Chromium for the check.
set -euo pipefail
# shellcheck source=scripts/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/common.sh"

first="${BUDEUL_BROWSER_SECURE_INPUT_PORT:-17330}"
case "$first" in 173[0-9][0-7]) ;; *) die "BUDEUL_BROWSER_SECURE_INPUT_PORT must be 173x0 to 173x7" ;; esac
service="http://127.0.0.1:$first"
input="http://127.0.0.1:$((first + 1))"
chat="$((first + 2))"
build=1
rules="$root/qa/secure-input/rules/fixture.json"
url=""
names=()
while (($#)); do
  case "$1" in
    --no-build) build=0 ;;
    --try)
      [ $# -ge 2 ] || die "--try needs the address of a login page"
      rules="${BUDEUL_BROWSER_SECURE_INPUT_RULES:-$root/qa/secure-input/rules/sites.json}" url="$2"
      shift
      ;;
    -h | --help)
      sed -n '2,16s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    -*) die "unknown option $1" ;;
    *) names+=("$1") ;;
  esac
  shift
done
[ -f "$rules" ] || die "no rules file $rules"
if [ "$build" = 1 ]; then
  "$root/scripts/build.sh" --fixture
  "$root/scripts/image.sh" --no-build
fi

name="budeul-browser-secure-input-$(openssl rand -hex 6)"
work="$(umask 077 && mktemp -d)"
container=""
cleanup() {
  local rc=$?
  if [ -n "$container" ]; then
    podman rm --force --time 5 --volumes "$container" >/dev/null || rc=1
  fi
  remove_token_secrets "$name"
  rm -rf "$work"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
write_tokens "$work/tokens.env"
token_secrets "$name" "$work/tokens.env"
settings=()
[ -n "$url" ] || settings+=(--env BUDEUL_BROWSER_ALLOW_LOOPBACK=1)
container="$(podman create --pull=never --name "$name" --volume /data "${token_args[@]}" \
  --env BUDEUL_BROWSER_MULTI_WORKSPACE=1 ${settings[@]+"${settings[@]}"} \
  --env BUDEUL_BROWSER_INPUT_LISTEN=0.0.0.0:7311 \
  --env BUDEUL_BROWSER_INPUT_URL="$input" \
  --env BUDEUL_BROWSER_INPUT_PARENTS="http://localhost:$chat" \
  --env BUDEUL_BROWSER_INPUT_RULES=/etc/budeul-browser/signin.json \
  --publish "127.0.0.1:$first:7310" --publish "127.0.0.1:$((first + 1)):7311" \
  "$(image_for "$(local_arch)")")"
install -m 644 "$rules" "$work/signin.json"
podman cp "$work/signin.json" "$container:/etc/budeul-browser/signin.json"
podman start "$container" >/dev/null
if ! curl -sf -o /dev/null --retry 60 --retry-delay 1 --retry-all-errors "$service/readyz"; then
  podman logs --tail 50 "$container" >&2 || true
  die "the service was not ready within 60 s"
fi

export NB_CONTAINER="$container" NB_SERVICE="$service" NB_INPUT="$input" NB_CHAT_PORT="$chat"
export NB_TOKENS="$work/tokens.env" NB_URL="$url"
if [ -n "$url" ]; then
  node "$root/qa/secure-input/try.mjs"
else
  "$root/scripts/fixture.sh" --no-build "$container" >/dev/null
  node "$root/qa/secure-input/e2e.mjs" ${names[@]+"${names[@]}"}
fi
