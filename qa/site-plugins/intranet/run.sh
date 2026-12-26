#!/usr/bin/env bash
# No host mounts or published ports. The test CA, deploy key, Git repository and
# package are generated inside an isolated disposable container.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
image=${1:?pass the locally built browser image}
template="${BUDEUL_BROWSER_OFFICIAL_PLUGINS_DIR:-$here/../../../../budeul-browser-plugins}/examples/erp"
test -f "$template/plugin.json" || { echo "Set BUDEUL_BROWSER_OFFICIAL_PLUGINS_DIR" >&2; exit 1; }
name="budeul-browser-qa-internal-$(openssl rand -hex 6)"
container=""
network=""
cleanup_private_qa() {
  local rc=$?
  if [[ -n $container ]]; then podman rm --force --volumes "$container" >/dev/null || rc=1; fi
  if [[ -n $network ]]; then podman network rm "$network" >/dev/null || rc=1; fi
  podman image rm "localhost/$name" >/dev/null 2>&1 || true
  exit "$rc"
}
trap cleanup_private_qa EXIT
podman build --pull=never --quiet -t "localhost/$name" --build-arg "BROWSER_IMAGE=$image" "$here"
network=$(podman network create --internal --disable-dns "$name")
container=$(podman run --detach --pull=never --name "$name" --network "$network" --volume /data \
  --user root --entrypoint /usr/bin/tini "localhost/$name" -- sleep 240)
podman cp "$template" "$container:/opt/erp"
podman cp "$here/probe.py" "$container:/opt/probe.py"
podman exec "$container" chmod 644 /opt/probe.py
podman exec -i "$container" bash <"$here/services.sh"
podman exec --detach --user browser --env HOME=/home/browser --env BUDEUL_BROWSER_MULTI_WORKSPACE=1 \
  --env BUDEUL_BROWSER_INTRANET_ORIGINS=https://erp.qa.internal:19443 --env BUDEUL_BROWSER_STEP_TIMEOUT=4 \
  "$container" bash -c 'exec budeul-browserd >/tmp/private-daemon.log 2>&1' >/dev/null
if ! podman exec --user browser --env HOME=/home/browser "$container" python3 -IBu /opt/probe.py; then
  podman exec "$container" tail -n 12 /tmp/erp/ssh-log /tmp/erp/web.log /tmp/private-daemon.log
  exit 1
fi
