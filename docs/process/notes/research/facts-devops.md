I read every file in nodeul-devops (README.md, docs/*, infra/*, bootstrap/*, environments/prod/*, .github/workflows/*, scripts/*) and all 15 commits of its git history. I also read AGENTS.md, README.md, .agents/skills/nodeul-deploy/SKILL.md, and the Dockerfiles and publish workflows of the two app repos the docs point to. The devops repo has no AGENTS.md or CLAUDE.md. I ran no kubectl, terraform or cloud commands. For the gitignored local files `*.tfstate` and `prod.auto.tfvars.json` I printed only the resource lists, the key names and two non-secret values. No secret values are printed below. The prose in the docs is Korean; quotes are translated.

**Current state, which matters for everything below:** the runtime is disposable. The local `nodeul-devops/infra/ncloud/runtime/terraform.tfstate` contains 0 resources. `nodeul-devops/docs/production.md:43` records `terraform destroy` finished on 2026-12-03 at 22:36 KST and only the reserved IP remains. `nodeul-devops/README.md:3-10` says the operator creates the runtime with `terraform apply` when it is needed and returns it with `terraform destroy`.

---

## 1. Nodes

- **Count and roles:** there is exactly one server. `ncloud_server.prod` has no `count` or `for_each`. K3s runs as a single server node with no agent or worker nodes:
  - `nodeul-devops/docs/cluster.md:10` says "single server, default SQLite".
  - `nodeul-devops/docs/production.md:8` says "single node K3s".
  - The node name is `noduel-prod` (`nodeul-devops/bootstrap/restore.sh:223`).
  - No taints, nodeSelectors or tolerations are defined anywhere, so app pods run on the control-plane node.
- **Terraform** (`nodeul-devops/infra/ncloud/runtime/main.tf:117-135`):
  ```
  resource "ncloud_server" "prod" {
    name                           = "noduel-prod"
    zone                           = local.zone            # "KR-1" (main.tf:3)
    server_image_number            = var.server_image_number
    server_spec_code               = "s2-g3a"
    fee_system_type_code           = "MTRAT"
    base_block_storage_size        = 50
    base_block_storage_volume_type = "CB1"
    is_protect_server_termination  = false
    network_interface { network_interface_no = ncloud_network_interface.prod.id  order = 0 }
  ```
- **Instance type:** `s2-g3a`. The Terraform has only the spec code. The CPU and memory figures come from the docs:
  - `nodeul-devops/docs/production.md:7`: "hourly `s2-g3a` (2 vCPU·8 GB), CB1 50 GB".
  - `nodeul-devops/infra/ncloud/README.md:8`: "2 vCPU·8 GB·50 GB CB1".
  - `nodeul-devops/infra/ncloud/runtime/tests/prod.tftest.hcl:32-42` asserts s2-g3a, MTRAT, 50, CB1, with the message "hourly 8 GB VM".
- **Architecture:** amd64 / x86-64.
  - `nodeul-devops/infra/ncloud/runtime/variables.tf:3`: "Public KVM Ubuntu LTS x86-64 image number available in KR-1."
  - `nodeul-devops/bootstrap/install.sh:21` refuses to run unless `uname -sm` is `Linux x86_64`.
  - Helm is installed from the `linux-amd64` archive (`nodeul-devops/bootstrap/install.sh:45-48`).
- **OS image:** Ubuntu 24.04 LTS, image number `104630229` (`nodeul-devops/infra/ncloud/README.md:19`). The same number is set in the gitignored `nodeul-devops/infra/ncloud/runtime/prod.auto.tfvars.json`.
- **Disk:** one 50 GB CB1 base block storage disk. No additional `ncloud_block_storage` resource exists. The disk is deleted on `terraform destroy` (`nodeul-devops/infra/ncloud/README.md:10,56`). Stopping the VM with `scripts/vm-power.py stop` keeps it (`nodeul-devops/docs/vm-operations.md:7-17`).
- **Region and zone:**
  - Provider `region = "KR"`, `site = "public"`, `support_vpc = true` (`nodeul-devops/infra/ncloud/runtime/versions.tf:23-29`).
  - Zone `KR-1` (`nodeul-devops/infra/ncloud/runtime/main.tf:3`).
- **Network:**
  - VPC `10.20.0.0/16` (main.tf:36-40).
  - PUBLIC subnet `10.20.1.0/24` (main.tf:44-52).
  - One NIC (main.tf:93-97).
  - ACG (main.tf:59-91): inbound TCP 22 and 6443 from `var.operator_ssh_cidr`; inbound TCP 80 and 443 from `0.0.0.0/0`; outbound TCP and UDP 1-65535 to `0.0.0.0/0`.
  - Pinned public IP `101.79.27.142`, reservation no. `147339853` (`nodeul-devops/infra/ncloud/pinned-address.json`). It is owned by `nodeul-devops/infra/ncloud/address/main.tf:21-35` with `prevent_destroy`.
- **Init script** (main.tf:99-115): creates the `nodeul` user with passwordless sudo and the operator's SSH key.

## 2. K3s

- **Version:** `k3s_version='v1.36.6+k3s1'` (`nodeul-devops/bootstrap/install.sh:5`). It is installed with the upstream `install.sh` at that tag, with only `INSTALL_K3S_VERSION` set and no `INSTALL_K3S_EXEC` (install.sh:70-73).
- **Flags:** the only config is the drop-in `/etc/rancher/k3s/config.yaml.d/nodeul.yaml` (install.sh:59-69):
  ```
  secrets-encryption: true
  https-listen-port: 6443
  tls-san:
    - "101.79.27.142"
  ```
  - The datastore is the default SQLite (`nodeul-devops/docs/cluster.md:10`).
  - Not set anywhere: `--disable`, `--flannel-backend`, `--disable-network-policy`, `--cluster-cidr`, `--service-cidr`, `max-pods`, kube-apiserver args and kubelet args. A grep for "disable" found only shellcheck comments and the Argo values.
- **Bundled components:**
  - **Traefik:** enabled and customized via `HelmChartConfig` (`nodeul-devops/bootstrap/traefik.yaml:1-23`), copied into the server manifests directory at install.sh:55. Chart `40.1.7+up40.1.0`, image `3.7.15`, Gateway API Standard CRD `v1.6.3` (`nodeul-devops/docs/cluster.md:11`).
  - **ServiceLB:** enabled. `nodeul-devops/docs/cluster.md:3`: "Traefik and K3s ServiceLB use the VM's 80·443".
  - **local-path provisioner:** not referenced anywhere in the repo, and not disabled by any flag in the repo.
  - **metrics-server:** not referenced anywhere in the repo, and not disabled by any flag in the repo.
  - Upstream K3s enables both of the last two by default. That is not stated in the repo.
- **Container runtime:** not specified (no `--docker` and no `--container-runtime-endpoint`). The upstream default is embedded containerd, which the repo does not state.
- **CNI and NetworkPolicy:** not specified (no flannel or CNI settings, no Calico or Cilium). The upstream defaults, flannel VXLAN plus the embedded network-policy controller, are not stated in the repo.
- **PodSecurity and admission:** not found.
  - Namespace `nodeul-prod` is created without labels: `k create namespace nodeul-prod --dry-run=client -o yaml | apply` (install.sh:122).
  - There are no `pod-security.kubernetes.io` labels, no admission configuration, and no policy engine (Kyverno or Gatekeeper).
- **RuntimeClass (gVisor or Kata):** not found.

## 3. Storage

- **StorageClass, PersistentVolume, PersistentVolumeClaim, StatefulSet:** none, both in the current tree and in all of `git log -p --all`.
- **Ncloud block storage CSI or NAS:** not found. The only Terraform resources are:
  - runtime root: `ncloud_vpc`, `ncloud_subnet`, `ncloud_access_control_group`, `ncloud_access_control_group_rule`, `ncloud_network_interface`, `ncloud_init_script`, `ncloud_server`, four `terraform_data` resources (registry_access, login_key, attachment, bootstrap) and `data.ncloud_public_ip`.
  - address root: `ncloud_public_ip` plus its data source.
- **Only volume in any manifest:** a Secret volume `nodeul-auth` mounted with subPath at `/etc/caddy/users.caddy` (`nodeul-devops/environments/prod/web.yaml:28-32,41-44`). There is no emptyDir and no hostPath.
- **App state is in memory:**
  - `nodeul-devops/README.md:31`
  - `nodeul-devops/docs/cluster.md:121`
  - `nodeul-devops/docs/releases.md:25`
- **Argo CD cannot sync storage objects as configured:** the AppProject `namespaceResourceWhitelist` allows only `apps/Deployment`, `""/Service` and `gateway.networking.k8s.io/HTTPRoute` (`nodeul-devops/bootstrap/argocd.yaml:12-18`). `clusterResourceWhitelist` is not set.

## 4. Ingress and TLS

- **Controller:** K3s-bundled Traefik with the Kubernetes Gateway provider (`nodeul-devops/bootstrap/traefik.yaml:7-19`):
  - `providers.kubernetesGateway.enabled: true`, `gatewayClass.enabled: true`, `gateway.enabled: false`
  - ports web 80 and websecure 443
- **Gateway `nodeul`** in `nodeul-prod` (`nodeul-devops/bootstrap/site.yaml.tpl:1-25`):
  - listener `http` on port 80
  - listener `https` on port 443 with `hostname: "${NODEUL_DOMAIN}"`, TLS `Terminate`, cert `nodeul-tls`
  - both listeners have `allowedRoutes.namespaces.from: Same`
- **Host:** `domain="noduel-prod.${ip//./-}.sslip.io"` (`nodeul-devops/bootstrap/restore.sh:26`), which gives `https://noduel-prod.101-79-27-142.sslip.io/` (`nodeul-devops/docs/production.md:6`). There is one hostname on the HTTPS listener and one dnsName on the Certificate.
- **cert-manager:**
  - v1.21.3 from an OCI chart with `crds.enabled=true` and `config.gatewayAPI.enabled=true` (`nodeul-devops/bootstrap/install.sh:88-90`).
  - Namespaced `Issuer letsencrypt` using the ACME v02 production directory with an HTTP-01 `gatewayHTTPRoute` solver (site.yaml.tpl:27-45).
  - `Certificate nodeul-tls` (site.yaml.tpl:47-58).
  - HTTP to HTTPS 301 redirect via HTTPRoute `redirect-https` (site.yaml.tpl:60-76).
  - The TLS and ACME Secrets are backed up to and restored from the operator's Mac (restore.sh:81-94,170-178; install.sh:123-131).
- **App route:** `HTTPRoute nodeul-web` sends all traffic on the `https` section to `web:8080` (`nodeul-devops/environments/prod/routes.yaml:1-12`).
- **Caddy in the web image:** applies `basic_auth` and runs `reverse_proxy api:8080` for `/api/v1/*` (`agent-navigator-web/Caddyfile:5-23`).
- **Long-lived connections:** Server-Sent Events are used.
  - `POST /api/v1/threads/{id}/runs` returns `text/event-stream` (`agent-navigator/crates/nodeul-server/src/lib.rs:16`; `agent-navigator/crates/nodeul-server/src/runs.rs:28,56`).
  - `nodeul-devops/docs/production.md:29` records an AG-UI stream of 34 events in about 1.84 s.
  - No timeout, flush or streaming settings exist in the Traefik values or the Caddyfile.
- **WebSocket:** not found in the devops repo, the Caddyfile, the server crates or the web `src`.
- **Load balancer:** there is no Ncloud LB resource. The public IP is attached directly to the VM by `terraform_data.attachment` and `lifecycle.py attach` (`nodeul-devops/infra/ncloud/runtime/main.tf:138-164`; `nodeul-devops/infra/ncloud/runtime/lifecycle.py:41-63`). K3s ServiceLB binds 80 and 443 (docs/cluster.md:3).
- **Argo CD UI:** ClusterIP only (`nodeul-devops/bootstrap/argocd-values.yaml:7-9`), reached by port-forward (`nodeul-devops/docs/releases.md:29`).

## 5. Deployment mechanics

- **Argo CD:**
  - Helm chart `argo-cd` 10.20.4 (app v3.6.4) in namespace `argocd` (`nodeul-devops/bootstrap/install.sh:91-92`; `nodeul-devops/docs/cluster.md:13`).
  - Values: `dex.enabled: false`, `applicationSet.replicas: 0`, `notifications.enabled: false`, `server.service.type: ClusterIP` (`nodeul-devops/bootstrap/argocd-values.yaml:1-9`).
- **One AppProject and one Application, both named `nodeul-prod`** (`nodeul-devops/bootstrap/argocd.yaml`). No ApplicationSet exists.
  - sourceRepos: only `https://github.com/nodeul-ai/nodeul-devops.git` (lines 7-8).
  - destinations: only namespace `nodeul-prod` on the in-cluster server (lines 9-11).
  - Resource whitelist: Deployment, Service and HTTPRoute (lines 12-18).
  - Application: `targetRevision: main`, `path: environments/prod` (lines 27-30).
  - Sync: automated `prune: true`, `selfHeal: true`; `ignoreDifferences` on `restartedAt` (lines 35-45).
- **Format:** plain YAML plus Kustomize, with no Helm charts for apps and no bases or overlays. `nodeul-devops/environments/prod/kustomization.yaml:1-7` sets `namespace: nodeul-prod` and lists the resources `api.yaml`, `web.yaml` and `routes.yaml`.
- **Bootstrap-managed objects (outside Argo):** Gateway, Issuer, Certificate, the redirect HTTPRoute, Secrets, and the AppProject and Application (`nodeul-devops/docs/cluster.md:18`; install.sh:132-148).
  - If no Git token is available, the snapshot manifests are applied directly with `kubectl apply` (install.sh:144-147).
  - The bootstrap waits for `deployment/api` and `deployment/web` by name (install.sh:157-158).
- **Namespaces in use:** `nodeul-prod`, `argocd`, `cert-manager`, `kube-system` (Traefik).
- **Images:**
  - `ghcr.io/nodeul-ai/agent-navigator:latest` and `ghcr.io/nodeul-ai/agent-navigator-web:latest`, both with `imagePullPolicy: Always` and `imagePullSecrets: [ghcr-pull]` (`nodeul-devops/environments/prod/api.yaml:18-23`; `nodeul-devops/environments/prod/web.yaml:16-21`).
  - CI enforces exactly this for `api` and `web` (`nodeul-devops/.github/workflows/gitops.yml:22-27`).
  - Tag policy: `latest` is the production tag; `sha-<commit>` and `vX.Y.Z` are for identification; there is no registry polling and no automatic version commits (`nodeul-devops/docs/releases.md:3-7`).
- **Pull secret:**
  - `ghcr-pull` (type `kubernetes.io/dockerconfigjson`) is created only in `nodeul-prod` (install.sh:132-133).
  - The pre-create check verifies only the two hard-coded packages: `PACKAGES = ("nodeul-ai/agent-navigator", "nodeul-ai/agent-navigator-web")` (`nodeul-devops/bootstrap/credentials.py:16,85-97`).
- **Adding a new service:** no procedure is documented. The nearest statements are:
  - "Argo CD syncs manifest changes in `main:environments/prod`" (`nodeul-devops/README.md:29`).
  - "Argo syncs only the app Deployment·Service·HTTPRoute in `environments/prod`" (`nodeul-devops/docs/cluster.md:18`).
  - Terraform is applied manually from the operator's Mac (`nodeul-devops/README.md:31`).

## 6. Existing workloads

| Workload | Kind | Replicas | Requests | Limits | Other |
|---|---|---|---|---|---|
| `api` (nodeul-prod), `nodeul-devops/environments/prod/api.yaml` | Deployment | 1, `strategy: Recreate` (l.6-8) | cpu 50m, memory 64Mi (l.34-37) | none | port 8080; readiness httpGet `/healthz`; env `NODEUL_ADDR` |
| `web` (nodeul-prod), `nodeul-devops/environments/prod/web.yaml` | Deployment | 1, strategy not set (l.6) | cpu 25m, memory 32Mi (l.33-36) | none | port 8080; readiness tcpSocket; Secret volume `nodeul-auth` |
| Services `api` and `web` | Service | n/a | n/a | n/a | type not set (so ClusterIP), port 8080 |
| Traefik, cert-manager, Argo CD | Helm releases | not defined in repo | not defined | not defined | chart defaults except the values quoted above |

- **NetworkPolicy:** not found.
- **ServiceAccount, Role, ClusterRole, RoleBinding:** not found. Both pods set `automountServiceAccountToken: false` (api.yaml:17, web.yaml:15).
- **securityContext:**
  - Container level on both pods: `allowPrivilegeEscalation: false` and `capabilities.drop: [ALL]` (api.yaml:38-41, web.yaml:37-40).
  - There is no pod-level securityContext, and no `runAsNonRoot`, `runAsUser`, `seccompProfile` or `readOnlyRootFilesystem` in any manifest.
  - The images set `USER 65532:65532` (`agent-navigator/Dockerfile:13`; `agent-navigator-web/Dockerfile:14`).
  - Traefik: `capabilities drop [ALL]`, `add [NET_BIND_SERVICE]` (`nodeul-devops/bootstrap/traefik.yaml:20-23`).
- **/dev/shm or any emptyDir:** not found.
- **Also not found:** liveness probes, PodDisruptionBudget, HPA, LimitRange, ResourceQuota, PriorityClass, nodeSelector, affinity, tolerations, ConfigMaps.

## 7. Secrets and configuration

- **How Secrets are made:** plain Secrets are created imperatively by `kubectl create secret ... --dry-run | apply` at bootstrap, from root-only files under `/etc/nodeul` on the VM (`nodeul-devops/bootstrap/install.sh:31-33,132-140`). None are stored in Git.
- **Secrets referenced (values not shown):**
  - `nodeul-prod/ghcr-pull`: image pull credential.
  - `nodeul-prod/nodeul-auth`: Caddy usernames and bcrypt hashes, mounted into `web`.
  - `argocd/nodeul-git`: repository Secret with the label `argocd.argoproj.io/secret-type=repository`.
  - `nodeul-prod/letsencrypt-account` and `nodeul-prod/nodeul-tls`: cert-manager Secrets, backed up to the operator's Mac.
- **Operator-side source files** are listed in `nodeul-devops/docs/cluster.md:26-35`.
- **Encryption at rest:** K3s `secrets-encryption: true` (install.sh:60).
- **Ncloud API keys:** read from `~/.ncloud/configure` through a sensitive, ephemeral module output (`nodeul-devops/infra/ncloud/profile/main.tf:6-25`), or from the `NCLOUD_ACCESS_KEY` and `NCLOUD_SECRET_KEY` environment variables (`nodeul-devops/scripts/ncloud_api.py:16-36`).
- **Terraform state:** local, with no backend block in `nodeul-devops/infra/ncloud/runtime/versions.tf`. It is gitignored (`nodeul-devops/.gitignore`, `nodeul-devops/infra/ncloud/.gitignore`).
- **Sealed Secrets, External Secrets, SOPS, Vault:** not found.
- **Configuration:**
  - The only env var in manifests is `NODEUL_ADDR` (api.yaml:27-29). There are no ConfigMaps.
  - The API image sets `ENV NODEUL_FIXTURES` (`agent-navigator/Dockerfile:12`).

## 8. Observability and object storage

- **Observability:** not found. There is no Prometheus, Grafana, Loki, OpenTelemetry, Jaeger or Tempo, Fluent or Vector, or metrics-server reference.
  - Checks in the docs are `kubectl get` and `describe` plus `curl` (`nodeul-devops/docs/cluster.md:99-122`).
  - Container logs appear only in the CI smoke tests (`docker logs`).
- **Object storage:** not found. There is no `ncloud_objectstorage_*` resource (resource list in section 3). TLS and ACME backups go to the operator's Mac (`~/.config/nodeul/prod/tls/`).

## 9. Image builds

- **This repo** builds no images. Its two workflows only validate:
  - `nodeul-devops/.github/workflows/gitops.yml` runs kustomize, image and pull-policy assertions, and shellcheck.
  - `nodeul-devops/.github/workflows/terraform.yml` runs fmt, validate, test and the unit tests.
  - An earlier `promote-image.yml` (a repository_dispatch job that committed digests) was deleted in commit `de870ee`.
- **App repos:** `agent-navigator/.github/workflows/publish-image.yml` and `agent-navigator-web/.github/workflows/publish-image.yml`.
  - Triggers: push to `main`, tags `v[0-9]+.[0-9]+.[0-9]+`, release published, and `workflow_dispatch` on main (lines 3-9).
  - Build: `docker build --platform linux/amd64` (api lines 82-88, web lines 82-88).
  - The image is smoke-tested and pushed as `sha-<rev>`, then `vX.Y.Z` and `latest` are set via `docker buildx imagetools create --prefer-index=false` (api l.108,133; web l.114,139).
  - **Single platform only.** There is no QEMU, no multi-platform `buildx build`, and no arm64. The app READMEs say the same: `agent-navigator/README.md:19`, `agent-navigator-web/README.md:13`, and `nodeul-devops/docs/releases.md:3`.
- **Base images:**
  - API: `rust:1.100.1-bookworm` to `debian:bookworm-slim`.
  - Web: `node:26-bookworm-slim` to `caddy:2.11.9-alpine`.
- **stonetread:** no image publish workflow. Its `ci.yml` and `soak.yml` start `mysql:9.7.4` only for tests, and `stonetread/compose.yaml` is local MySQL for development.
- **Browser workloads:** no Chromium, Chrome, Playwright or Puppeteer reference exists anywhere in nodeul-devops.