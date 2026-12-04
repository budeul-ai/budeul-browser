# M4 harness side: report (harness implementer)

Handoff: `coordinator-state.md`, section "15:09 — my M2 gate passed; checkpoint m2.tgz;
measured QA, M4 and Korean typing sent", item "Handoff to the harness ... M4", and the
seccomp ruling of 15:19. Static work only while QA measures: no build, e2e or smoke was run.
Written 2026-12-04.

## What was written

- `deploy/k8s/` (new), rendered with kustomize:
  - `kustomization.yaml`: the whole example (`namespace` plus `agents/a1`), how to make the
    two token files and apply.
  - `namespace/`: Namespace `nodeul-browser` (Pod Security enforce `baseline`, warn
    `restricted`) and the NetworkPolicy of every browser pod: in from namespace `nodeul-prod`
    (nodeul-devops' app namespace; the API's pods `app: nodeul-api` as a commented narrowing)
    on TCP 7310 only; out to kube-dns (UDP/TCP 53) and to 0.0.0.0/0 and ::/0 without the
    ranges `nb-driver`'s address rules always refuse (design 8.6).
  - `agent/`: StatefulSet `browser` (replica 1, claim `data` 5Gi RWO kept on delete and
    scale-down, emptyDir Memory 16Mi at `/run`, Secret as files at
    `/etc/nodeul-browser/tokens` mode 0440 via fsGroup 1000, `*_TOKEN_FILE`, liveness
    `/healthz`, readiness `/readyz`, grace 30 s, requests 500m/768Mi, limits 2/2Gi, uid/gid
    1000, no privilege escalation, all capabilities dropped, no service account token, no
    service links, no seccomp profile set) and ClusterIP Service `browser` on 7310.
    Image `ghcr.io/nodeul-ai/nodeul-browser:0.1.0` (not published).
  - `agents/a1/`: the instance (nameSuffix `-a1`, label `nodeul.ai/agent: a1` in selectors,
    secretGenerator from `agent-token` and `control-token`, both git-ignored), with the
    seccomp component commented out.
  - `seccomp/`: `convert.py`, the two Localhost profiles `nodeul-browser-amd64.json` and
    `-arm64.json`, and a kustomize Component that sets `seccompProfile: Localhost
    nodeul-browser.json`.
- `dev/k8s-check.sh` (new): the offline check (below).
- `dev/live.sh` (new): opens the live view of `nodeul-browser-dev` (or
  `NODEUL_BROWSER_LIVE_NAME`) for a person; controller by default, `viewer`, `--label`,
  `--ttl`, `--no-open`. The token goes from `podman exec ... live-token` into the script's
  memory, then into a mode-600 page in a private temp directory that redirects to
  `/live/#token=...`; the page is opened and removed 30 s later. It refuses a token that is
  not 64 hex digits and a port not published on 127.0.0.1:173xx.
- `README.md`: rewritten in Korean (what it is, layout, build and run, the five tools by
  example, the live view and sign-in, approvals, bot checks, the settings table, Kubernetes
  with the TLS note, security notes, limits, QA, licence).
- `AGENTS.md`: `dev/k8s-check.sh` in "Before you finish", smoke about 2 min, a section "The
  live view for a person", the driver, guard, live, deploy, README and QA in "Where things
  are", `bot_check` among the MCP tool errors.
- Sweep: `dev/smoke.sh` header (no longer "the M0 smoke test" only; about two minutes);
  `fixtures/README.md` hCaptcha frame address (`real/captcha/v1/abc123/static/hcaptcha.html`
  from ORIGIN_B, was `/static/hcaptcha.html`). No dead file found: every script in `dev/` is
  used, every file under `fixtures/` is named by `fixtures/README.md`, and no removed route,
  `ALLOW_PRIVATE` or old setting name is left in `dev/`, `AGENTS.md` or `fixtures/README.md`
  (the only `ALLOW_PRIVATE` left is the README's sentence on the daemon refusing it).

## The seccomp profiles

- Source: `/usr/share/containers/seccomp.json` of containers-common 0.67.0-1.fc43 (Apache-2.0),
  read from this Mac's podman machine (podman 5.8.2) with `podman machine ssh cat`. It is the
  profile `dev/smoke.sh` runs under, where `chrome://sandbox` says "Layer 1 Sandbox:
  Namespace" and "adequately sandboxed".
- `convert.py` resolves its Docker-format rules for one architecture and a container with no
  capability, writes the OCI format the kubelet passes on, keeps `clone`, `clone3`, `unshare`,
  adds `chroot` (the source allows it only with CAP_SYS_CHROOT), and takes out `mount`,
  `umount`, `umount2`, `pivot_root`, `setns` and the new mount API. It fails if a call would be
  both allowed and refused. Output: amd64 24 rules (362 calls allowed, 58 refused), arm64 23
  (366, 58); default action ERRNO 38 (ENOSYS) as in the source.
- **Never run**: neither profile was loaded by podman (`--security-opt seccomp=...`) or by a
  kubelet. Nothing proves yet that Chromium starts sandboxed under them. The check to make
  once QA is done: `podman run --cap-drop=all --security-opt
  seccomp=deploy/k8s/seccomp/nodeul-browser-arm64.json` with the dev image and
  `chrome://sandbox` as `dev/smoke.sh` reads it (and the same without `chroot` to see it fail).

## How the manifests were validated (offline)

- `kustomize build` (standalone kustomize v5.8.1) and `kubectl kustomize` (kubectl client
  v1.36.3, its built-in kustomize v5.8.1; no server involved) render all five objects, both
  as they are and with the seccomp component.
- `yq eval` parses every YAML file; `jq` and Python parse both profiles.
- `dev/k8s-check.sh`: renders both variants in a temp copy with throwaway tokens and checks,
  with Python and PyYAML: the keys of each object against a hand-written list of the fields
  these manifests use (not the API schema), selectors and labels, serviceName, the Secret
  reference and keys, token length and difference (values never shown), the env and mounts,
  probes, grace above 9 s, non-root and capabilities, memory request and limit, the seccomp
  setting of each variant, Pod Security baseline/restricted by hand, and the NetworkPolicy's
  ranges with Python's `ipaddress` (cluster, node, metadata and private addresses refused,
  public ones not). 124 checks pass; a doctored copy (grace 5 s, port 7311) fails as it should.
- Not available: kubeconform and kubeval are not installed and nothing was downloaded;
  `kubectl apply --dry-run=client` needs an API server even with `--validate=false` (tried
  with a kubeconfig pointing at 127.0.0.1:1: it hangs on discovery), and no cluster was
  contacted. So the manifests were never checked against the Kubernetes API schema.

## Not verified

- Anything on a cluster: the StatefulSet starting, fsGroup on a local-path volume, the daemon
  making its run directory in the `/run` emptyDir, the Secret files readable by uid 1000 and
  not by 65534, the probes, the NetworkPolicy under K3s (and its fail-open window at pod
  start), Pod Security admission.
- The seccomp profiles (above).
- `dev/live.sh` against a real container: tested only with a stand-in `podman` and `open`
  (the page is mode 600 in a 700 directory, the redirect is right, the token is in no output,
  bad tokens, bad `--ttl` and a foreign container name are refused). Not run against
  `nodeul-browser-dev` (someone else's, and opening a browser on the owner's screen).
- The README's example outputs are taken from e2e logs (snapshot) and design 4.3 (act,
  request_help); the CLI lines follow AGENTS.md and were not run now.
- A read-only root filesystem (not tried), a `/dev/shm` volume (left out as design 10 says),
  `hostUsers: false`, amd64.

## 17:42 handoff: `live::a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can`

### Cause (reproduced)

- Probe 1 (a temporary bare page, `tab new` + snapshot 30 times on my own container,
  `final`, 17318): at script time `screenX screenY outerWidth outerHeight` were `0 0 0 0` in
  14 of 30 new tabs. `innerWidth x innerHeight` was already `1280x713` every time. On `load`
  and 500 ms later all four were right (`0 0 1280 800`). No `resize` event fired in any round:
  the viewport does not change when the outer size arrives.
- So a page that computes its point once at script time keeps a wrong point for good. With
  live.html's layout that is about `0,-455`. The old `point()` took the digits and commas,
  `"0,"`, and panicked at `y.parse()`. That is the line in the coordinator's report.
- `live.html` itself did not fail in those 30 rounds: its stylesheet holds the script back
  long enough. Probe 2, a copy of `live.html` without the stylesheet, plus the old formula run
  once: the old line said `3,-459` in 7 of 20 opens. The new `#where` in the same page gave
  `643,341` at the first read every time.
- The coordinator's reading holds, made precise: not a negative `outerHeight - innerHeight`
  of an unsized tab, but the window's outer size and place not yet known (0) to a new
  renderer when the script runs early. No event follows, and the test read once.
- Not a product finding in the sense asked. The tab has its size (`inner*`) before the script
  runs, and the window rect is there by `load`, before the daemon reports the navigation. An
  observation for whoever owns real-site behaviour: early scripts of about half of new tabs
  see `outerWidth == outerHeight == 0`, a known headless tell that bot checks look for. Not
  checked on real sites.
- Both probes were temporary and are removed (`fixtures/zz-probe*.html`,
  `tests/e2e/zz_probe.rs` and its `mod` line). Logs:
  `scratchpad/probe1-window-size.log` and `scratchpad/probe2.log`.

### Changes

- `fixtures/live.html`, `help/sign-in.html`, `fullscreen.html`:
  - `#where` says `계산 전` until `outerWidth >= innerWidth > 0` and
    `outerHeight >= innerHeight > 0`;
  - it is recomputed on `resize`, `load`, `pageshow`, `visibilitychange` and by a 100 ms
    `setInterval`;
  - the text is written only when it changes, so the driver's 300 ms DOM quiet is not
    disturbed;
  - fullscreen's `#size` works the same way (`계산 전` while inner is 0).
  - `fixtures/README.md` group 22 explains it, and the Timers table has the interval.
- `crates/nb-e2e/src/session.rs`:
  - new `Session::page_when(what, read)` reads the whole tab every 200 ms until `read`
    finds something, at most 10 s (`PAGE_WAIT`), and panics with `what` and the last text
    read;
  - `point()` uses it with `screen_point()`, which accepts only X,Y on 1..1280 x 1..800,
    takes `-` so `0,-455` parses as off-screen, and returns None for `계산 전`;
  - a unit test covers `screen_point`.
- Read-once sweep of group 22:
  - `live::a_controller_clicks…`:
    - the "nothing got through" check is now `lacks("포커스: 라이브 입력")`, a 1 s
      grace, then `sees("마우스 클릭: 0")`;
    - the final read became `sees` for `포커스: 라이브 입력` / `마우스 클릭: 1` /
      `키: a b c`, then the field value.
  - `live::the_agent_finds_the_clipboard_empty_after_a_hand_back`: `lacks("clip-wipe-check")`
    before the final empty-field check, so a late paste would show.
  - `policy::a_person_who_types_a_file_or_source_address_gets_the_block_page`: waits for the
    block page with `page_when` instead of one read after fixed sleeps.
  - `policy::size_of`: `sees(PAGE_SIZE)` first.
  - Left as they were, because they already wait:
    - `help::a_person_signs_in…`, which ends on `sees`;
    - the clipboard cases, which use `sees("붙여넣기: 1")`, and the paste default action
      runs in the same task;
    - `policy::not_entered`, with its deliberate 1 s.

### Proof

- The fixed case 20 times in a row: each run a fresh `nodeul-browser-e2e-h` on 17318, `final`
  with `--no-build`, 20/20 ok (`scratchpad/loop20-a/summary.txt`).
- Once each, all ok:
  - `live::` (8), `policy::` (2), `help::` (4), `control::` (10), and
    `trace::no_picture_is_taken_while_a_person_has_the_browser`: 25/25;
  - in the settings phase, the two cases on `help/sign-in.html`: 2/2.
- `cargo fmt -p nb-e2e --check` and `cargo clippy -p nb-e2e --all-targets -- -D warnings` are
  clean. `cargo test -p nb-e2e --lib` is 2/2.
- No full e2e run. Nothing is left: no e2e-h container, volume or secret, and 17318 is free.
