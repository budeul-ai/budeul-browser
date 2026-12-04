# shellcheck shell=bash
# Shared settings of the scripts. Sourced, not run. Works with bash 3.2 (macOS).

# shellcheck disable=SC2034 # used by the scripts that source this file
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# NODEUL_BROWSER_IMAGE_TAG: the tag to build and run instead of dev, so that a second copy of
# the tree does not replace the image others use.
image_tag="${NODEUL_BROWSER_IMAGE_TAG:-dev}"
case "$image_tag" in
  *[!a-z0-9.-]* | "") echo "NODEUL_BROWSER_IMAGE_TAG may hold only a-z, 0-9, . and -" >&2 && exit 1 ;;
esac
# Where cargo puts what it builds (an absolute CARGO_TARGET_DIR, or target/ in the tree).
target_dir="${CARGO_TARGET_DIR:-$root/target}"

# The daemon's user in the image (image/Containerfile). Anything that stands in for the agent
# runs as nobody instead, like the fixture server.
daemon_uid=1000
agent_user=65534:65534

die() {
  echo "$(basename "$0"): $*" >&2
  exit 1
}

# The architecture the podman machine runs.
local_arch() {
  case "$(podman info --format '{{.Host.Arch}}')" in
    arm64 | aarch64) echo arm64 ;;
    amd64 | x86_64) echo amd64 ;;
    *) die "podman runs on an architecture that has no build here" ;;
  esac
}

# musl_target ARCH: the Rust target the binaries for ARCH are built for.
musl_target() {
  case "$1" in
    arm64) echo aarch64-unknown-linux-musl ;;
    amd64) echo x86_64-unknown-linux-musl ;;
  esac
}

# image_for ARCH: localhost/nodeul-browser:dev for the local architecture, :dev-amd64 for amd64
# on an arm64 machine.
image_for() {
  if [ "$1" = "$(local_arch)" ]; then
    echo "localhost/nodeul-browser:$image_tag"
  else
    echo "localhost/nodeul-browser:$image_tag-$1"
  fi
}

# write_tokens FILE: a fresh agent and control token, mode 600. They never reach the terminal.
write_tokens() {
  (
    umask 077
    printf 'NODEUL_BROWSER_AGENT_TOKEN=%s\nNODEUL_BROWSER_CONTROL_TOKEN=%s\n' \
      "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" >"$1"
  )
}

# token_secrets NAME TOKENS: (re)creates the podman secrets NAME-agent-token and
# NAME-control-token from the env file TOKENS through a pipe (never argv), and sets token_args
# to the podman run flags that mount them as files only the daemon's user can read. A process
# started with podman exec as any other user finds the tokens neither in its environment nor
# on disk.
token_secrets() {
  local owner="uid=$daemon_uid,gid=$daemon_uid,mode=0400"
  sed -n 's/^NODEUL_BROWSER_AGENT_TOKEN=//p' "$2" |
    podman secret create --replace "$1-agent-token" - >/dev/null
  sed -n 's/^NODEUL_BROWSER_CONTROL_TOKEN=//p' "$2" |
    podman secret create --replace "$1-control-token" - >/dev/null
  token_args=(
    --secret "$1-agent-token,type=mount,target=/run/secrets/agent-token,$owner"
    --secret "$1-control-token,type=mount,target=/run/secrets/control-token,$owner"
    --env NODEUL_BROWSER_AGENT_TOKEN_FILE=/run/secrets/agent-token
    --env NODEUL_BROWSER_CONTROL_TOKEN_FILE=/run/secrets/control-token
  )
}

# remove_token_secrets NAME: removes what token_secrets NAME made, once no container uses it.
remove_token_secrets() {
  podman secret rm "$1-agent-token" >/dev/null 2>&1 || true
  podman secret rm "$1-control-token" >/dev/null 2>&1 || true
}
