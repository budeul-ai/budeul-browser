#!/usr/bin/env bash
# Run against a prebuilt local release image. No host mounts, published ports, or desktop.
#   BUDEUL_BROWSER_IMAGE_TAG=dev qa/server-workspaces/run.sh
#   qa/server-workspaces/run.sh localhost/budeul-browser:dev
set -euo pipefail
# shellcheck source=scripts/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/common.sh"
case ${1:-} in
  --help|-h) echo "Usage: qa/server-workspaces/run.sh [LOCAL_IMAGE]"; exit 0 ;;
  -*) die "expected a local image name" ;;
esac
if (( $# > 1 )); then die "expected at most one local image name"; fi
image="${1:-$(image_for "$(local_arch)")}"
name="budeul-browser-workspaces-$(openssl rand -hex 10)"
work="$(umask 077 && mktemp -d)"
container=""
cleanup() {
  local rc=$?
  if [[ -n $container ]]; then
    podman rm --force --time 15 --volumes "$container" >/dev/null || rc=1
  fi
  remove_token_secrets "$name"
  if [[ -f $work/tokens.env ]]; then rm "$work/tokens.env"; fi
  rmdir "$work"
  exit "$rc"
}
trap cleanup EXIT
write_tokens "$work/tokens.env"
token_secrets "$name" "$work/tokens.env"
container="$(podman create --pull=never --name "$name" --network none --volume /data \
  "${token_args[@]}" --env BUDEUL_BROWSER_MULTI_WORKSPACE=1 --env BUDEUL_BROWSER_ALLOW_LOOPBACK=1 \
  --env BUDEUL_BROWSER_LISTEN=127.0.0.1:7310 "$image")"
podman start "$container" >/dev/null

# Reuse the desktop suite's local pages and real HTTP MCP client. The release
# image already includes Python 3 with Openbox. No host Python environment needed.
# Keep the repository-relative path used by the shared MCP client's
# serverInfo icon comparison, including when running outside a checkout.
test_root=/opt/budeul-server-qa
test_dir="$test_root/qa/desktop"
podman exec --user root "$container" install -d -m 755 "$test_dir" "$test_root/packaging/desktop"
podman cp "$root/packaging/desktop/icon-32.png" "$container:$test_root/packaging/desktop/"
for file in "$root/qa/desktop/"{desktop_mcp,installed,smoke,workspace_isolation}.py \
            "$root/qa/server-workspaces/server.py"; do
  podman cp "$file" "$container:$test_dir/"
done
podman exec --user root "$container" chmod -R a+rX "$test_root"

# Only the owner launches workspaces. Run the fixture at an independent UID.
phase() {
  podman exec --detach --user "$agent_user" "$container" python3 -EB "$test_dir/server.py" fixture >/dev/null
  podman exec --user "$daemon_uid:$daemon_uid" "$container" python3 -EBu "$test_dir/server.py" "$1"
}
phase exercise
podman exec --user "$agent_user" "$container" python3 -EBu "$test_dir/server.py" permissions
podman restart --time 20 "$container" >/dev/null
phase recovery
echo "PASS server workspaces (single Chromium, shared profile, separate MCP, restart)"
