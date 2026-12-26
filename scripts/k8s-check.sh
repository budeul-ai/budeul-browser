#!/usr/bin/env bash
# Checks deploy/k8s offline, without a cluster. Renders it with kustomize (or kubectl's own
# kustomize, which needs no server) in a copy with two throwaway token files, as it is, with
# the seccomp component and with the input area, and checks what would fail silently on a cluster: the selectors of the
# Service and the NetworkPolicy, the addresses the NetworkPolicy keeps the browser from, the
# pod's security settings, the settings that must never be on, the grace period. Then the
# seccomp profiles. Field names and references are left to the API server and kustomize.
#
#   scripts/k8s-check.sh
set -euo pipefail
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
umask 077
python3 -I -c 'import yaml' 2>/dev/null || die "needs python3 with PyYAML"
if command -v kustomize >/dev/null 2>&1; then
  render() { kustomize build "$1"; }
else
  render() { kubectl kustomize "$1"; }
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cp -R "$root/deploy/k8s" "$work/k8s"
for token in agent-token control-token; do
  openssl rand -hex 32 >"$work/k8s/agents/a1/$token"
done
mkdir "$work/localhost"
printf 'resources: [../k8s]\ncomponents: [../k8s/seccomp]\n' >"$work/localhost/kustomization.yaml"
render "$work/k8s" >"$work/plain.yaml"
render "$work/localhost" >"$work/localhost.yaml"
printf 'components:\n  - input\n' >>"$work/k8s/agents/a1/kustomization.yaml"
render "$work/k8s" >"$work/input.yaml"

python3 -I - "$work" "$root/deploy/k8s/seccomp" <<'PYTHON'
import ipaddress, json, sys, yaml
from pathlib import Path

failed = 0
def check(ok, what):
    global failed
    print(("ok   " if ok else "FAIL ") + what)
    failed += not ok

for variant in ("plain", "localhost", "input"):
    docs = [d for d in yaml.safe_load_all(open(f"{sys.argv[1]}/{variant}.yaml")) if d]
    one = lambda kind: next(d for d in docs if d["kind"] == kind)
    policies = {d["metadata"]["name"]: d for d in docs if d["kind"] == "NetworkPolicy"}
    sts, svc, np_ = one("StatefulSet"), one("Service"), policies.pop("budeul-browser")
    labels = sts["spec"]["template"]["metadata"]["labels"]
    picks = lambda selector: all(labels.get(k) == v for k, v in selector.items())
    pod = sts["spec"]["template"]["spec"]
    c = pod["containers"][0]
    psc, csc = pod["securityContext"], c["securityContext"]
    env = {e["name"] for e in c.get("env", [])}
    check(picks(svc["spec"]["selector"]), f"{variant}: the Service selects the pod")
    check(picks(np_["spec"]["podSelector"]["matchLabels"]), f"{variant}: the NetworkPolicy selects the pod")
    check(not env & {"BUDEUL_BROWSER_DEV_CDP", "BUDEUL_BROWSER_ALLOW_LOOPBACK", "BUDEUL_BROWSER_ALLOW_PRIVATE", "BUDEUL_BROWSER_INTRANET_ORIGINS"},
          f"{variant}: no raw CDP, loopback or removed setting")
    check(psc["runAsNonRoot"] and psc["runAsUser"] == 1000, f"{variant}: non-root, uid 1000")
    check(csc["allowPrivilegeEscalation"] is False and csc["capabilities"]["drop"] == ["ALL"]
          and not csc["capabilities"].get("add") and not csc.get("privileged"),
          f"{variant}: no privilege escalation, no capabilities")
    check(pod["automountServiceAccountToken"] is False, f"{variant}: no service account token")
    check(not any(pod.get(k) for k in ("hostNetwork", "hostPID", "hostIPC"))
          and all("hostPath" not in v for v in pod["volumes"]), f"{variant}: no host namespaces or hostPath")
    check(pod["terminationGracePeriodSeconds"] > 9, f"{variant}: grace above the daemon's 9 s stop")
    want = None if variant != "localhost" else {"type": "Localhost", "localhostProfile": "budeul-browser.json"}
    check(psc.get("seccompProfile") == want, f"{variant}: seccomp profile {want}")
    spec = np_["spec"]
    check(spec["policyTypes"] == ["Ingress", "Egress"], f"{variant}: both directions are policed")
    check(spec["ingress"] == [{"from": [{"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "budeul-prod"}}}],
                               "ports": [{"protocol": "TCP", "port": 7310}]}], f"{variant}: in: the app's namespace, TCP 7310 only")
    blocks = [p["ipBlock"] for r in spec["egress"] for p in r["to"] if "ipBlock" in p]
    def reachable(address):
        ip = ipaddress.ip_address(address)
        return any(ip in ipaddress.ip_network(b["cidr"])
                   and not any(ip in ipaddress.ip_network(e) for e in b.get("except", [])) for b in blocks)
    for address in ("10.43.0.10", "10.42.0.5", "172.16.1.1", "192.168.0.1", "169.254.169.254",
                    "100.64.0.1", "127.0.0.1", "224.0.0.1", "255.255.255.255", "0.0.0.0", "fd00::1",
                    "fe80::1", "::1"):
        check(not reachable(address), f"{variant}: out to {address} is refused")
    for address in ("1.1.1.1", "223.130.200.104", "2606:4700::1111"):
        check(reachable(address), f"{variant}: out to {address} is allowed")
    ports = {p["name"]: p["port"] for p in svc["spec"]["ports"]}
    kinds = {d["kind"] for d in docs}
    if variant != "input":
        check(ports == {"http": 7310} and not policies and "Ingress" not in kinds, f"{variant}: no input area")
        continue
    values = {e["name"]: e for e in c["env"]}
    settings = one("ConfigMap")
    ref = lambda name: values[f"BUDEUL_BROWSER_INPUT_{name}"]["valueFrom"]["configMapKeyRef"]
    check(values["BUDEUL_BROWSER_MULTI_WORKSPACE"]["value"] == "1" and ports == {"http": 7310, "input": 7311}
          and values["BUDEUL_BROWSER_INPUT_LISTEN"]["value"] == "0.0.0.0:7311", "input: a multi-workspace server with a listener of its own")
    volume = next(v for v in pod["volumes"] if v["name"] == "input")["configMap"]
    check(settings["metadata"]["namespace"] == sts["metadata"]["namespace"]
          and {ref("URL")["name"], ref("PARENTS")["name"], volume["name"]} == {settings["metadata"]["name"]}
          and {ref("URL")["key"], ref("PARENTS")["key"], "signin.json"} == set(settings["data"]), "input: its settings are found")
    ingress = one("Ingress")["spec"]
    (rule,), (tls,) = ingress["rules"], ingress["tls"]
    (path,) = rule["http"]["paths"]
    check(settings["data"]["url"] == f"https://{rule['host']}" and tls["hosts"] == [rule["host"]]
          and settings["data"]["url"] not in settings["data"]["parents"].split(","), "input: one host with TLS, not the app's")
    check(path["path"] == "/input/v1/" and path["backend"]["service"] == {"name": svc["metadata"]["name"], "port": {"name": "input"}},
          "input: only the input area is behind it")
    (extra,) = policies.values()
    check(picks(extra["spec"]["podSelector"]["matchLabels"]) and extra["spec"]["policyTypes"] == ["Ingress"]
          and [p["port"] for r in extra["spec"]["ingress"] for p in r["ports"]] == [7311], "input: in for the proxy: 7311 only")
    check(json.loads(settings["data"]["signin.json"])["version"] == 1, "input: the sign-in rules are JSON")

for arch, native in (("amd64", "SCMP_ARCH_X86_64"), ("arm64", "SCMP_ARCH_AARCH64")):
    profile = json.loads((Path(sys.argv[2]) / f"budeul-browser-{arch}.json").read_text())
    allowed, refused = set(), set()
    for rule in profile["syscalls"]:
        if not rule.get("args"):
            (allowed if rule["action"] == "SCMP_ACT_ALLOW" else refused).update(rule["names"])
    check(profile["architectures"][0] == native and profile["defaultAction"] != "SCMP_ACT_ALLOW",
          f"seccomp {arch}: its architecture, refuses what it does not name")
    check({"clone", "clone3", "unshare", "chroot"} <= allowed, f"seccomp {arch}: allows what the sandbox needs")
    check(not {"mount", "umount2", "pivot_root", "setns", "open_tree", "fsopen"} & allowed,
          f"seccomp {arch}: no mounts, no setns")
    check(not allowed & refused, f"seccomp {arch}: no call both allowed and refused")
sys.exit(f"{failed} check(s) failed" if failed else 0)
PYTHON
echo "deploy/k8s: all checks passed"
