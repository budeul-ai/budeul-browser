# Design spec, part C: live view, image, pod, security, scope of this build, open decisions (main session decisions)

Labels as before: FACT (verified, source), DECISION, OPEN, TARGET, RISK. FACT sources here: research-platform.md, research-cdp.md, facts-*.md in this directory, the probe page.
Owner direction, 2026-12-03/04: finish design, implementation and verification of budeul-browser in one go, with self-review passes (bugs, refactoring, dead code, performance and efficiency); fix goal and design in files first because context is compacted often; StoneTread and the cloud environment are early, so they must not constrain the budeul-browser design.

## C1. Live view and take-control (changes B6)

- B6 said the live view follows B3; with our own image that pointed at a CDP screencast. DECISION: the live view is the whole X display, carried as the RFB (VNC) protocol over a WebSocket that the daemon relays and filters. The owner has not confirmed this change; it is listed under open decisions with this default.
- Why not a CDP screencast. FACT: it captures one tab's compositor output, top-level frame only; a hidden tab yields no frames. By the code (untested) it does not show the browser UI, permission, password, payment or WebAuthn sheets, or print dialogs; `window.open` popups are separate targets (research-platform Q1). A person who types a password must see the real address bar, and payment and sign-in flows open popups and browser-level sheets. Computer use later needs the display too.
- Why RFB. FACT: among the display-level options it is the only one that fits a gateway that speaks only HTTP and WebSocket; neko needs a separate UDP/TCP media port (research-platform Q1, inference there). FACT: Anthropic's computer-use container uses X + VNC + noVNC; Kernel uses neko; Steel uses CDP screencast (same source).
- Display server: Xvnc (TigerVNC's X server with VNC built in) instead of Xvfb plus a screen scraper. FACT: x11vnc declares itself unmaintained; Xvnc can listen on a Unix socket only (`-rfbunixpath`, `-rfbport -1`) per the upstream man page, Debian's build not yet checked (research-platform Q1, Q2). DECISION: Xvnc listens on a Unix socket that only the daemon's user can open, with no VNC password; nothing VNC is reachable over TCP.
- Window manager: openbox. FACT: Chromium's maximise is a window-manager request and every project that exposes the display ships a window manager (research-platform Q2).
- Screen 1280x800. FACT: within Anthropic's recommended sizes for web use (research-platform Q3).
- Relay: `GET /v1/live?token=...` upgrades to a WebSocket carrying RFB. Server-to-client bytes pass through. Client-to-server messages are parsed strictly by the daemon: key, pointer and clipboard messages are forwarded only from the one connection that holds control while the state is HUMAN, and dropped otherwise; resize requests are always dropped; the list of encodings a client may ask for is cut down to a fixed allow-list so that protocol extensions the parser does not know cannot be switched on; an unknown message type closes the connection. FACT: noVNC's view-only mode is enforced in the client only (research-platform Q1), so read-only must be enforced here.
- Tokens: `POST /v1/live-tokens` (control scope) returns a random token with a role (`viewer` or `controller`), a label for the person and an expiry of a few minutes; the daemon keeps them in memory.
- Viewer: noVNC (MPL-2.0) in the web app later. For this build the daemon serves a small viewer page with a vendored copy of noVNC so the human flow can be exercised with nothing else running.
- Agent and human input do not mix. FACT (from code, untested): CDP input goes to the renderer and never moves the X pointer; X input goes to the focused window; nothing arbitrates (research-platform Q3). The control state machine (part A4) is the arbiter.

## C2. Image

- Base: Debian 13 (trixie) slim. Browser: Debian's `chromium` package plus `chromium-l10n`. FACT: Debian's chromium ships only the en-US language pack, so `--lang=ko` silently falls back without `chromium-l10n` (research-platform Q7); this explains the probe's English login pages.
- FACT: Debian chromium exists for amd64 and arm64, is open source and redistributable, plays H.264/AAC, and does not ship Widevine; Google Chrome's terms forbid redistribution; Chrome for Testing is for testing and has no stated licence (research-platform Q6). Limit to state: DRM video will not play. FACT: Debian is at M156 while upstream stable is M158, and security updates land 1 to 6 days after upstream; so the image is rebuilt on a schedule and on Debian security advisories.
- Packages: chromium, chromium-l10n, tigervnc-standalone-server, openbox, fonts-noto-cjk, fonts-nanum, fonts-noto-color-emoji, fonts-liberation, locales (ko_KR.UTF-8), tzdata, a small init, ca-certificates. No Python, no shell tools beyond the base, no agent-browser.
- Locale and time zone: `--lang=ko`, `LANG=ko_KR.UTF-8`, `TZ=Asia/Seoul` (FACT: research-platform Q7).
- WebGL: `--use-gl=angle --use-angle=swiftshader-webgl --enable-unsafe-swiftshader`. FACT: the automatic software fallback is gone at M158, headful on X11 does not add SwiftShader by itself, and Debian ships the SwiftShader libraries (research-platform Q5); this explains the probe's missing WebGL. To be confirmed by an end-to-end test.
- Other flags: `--remote-debugging-pipe`, `--user-data-dir=/data/profile`, `--no-first-run`, `--no-default-browser-check`, `--hide-crash-restore-bubble`, `--password-store=basic`, window size and position. No flag whose purpose is to hide automation.
- Managed policy file: password manager off, card and address autofill off, browser sign-in and sync off, notifications, location, camera and microphone denied, translate prompt off, no download prompt with downloads going to `/data/downloads`, background mode off, metrics off.
- Chromium sandbox stays on; Chromium and the daemon run as one non-root user; nothing else runs under that user. FACT: the probe image already ran Chromium as non-root without `--no-sandbox` under podman (probe A).
- Binaries `budeul-browserd` and `budeul-browser` are static and copied in. Image name `ghcr.io/budeul-ai/budeul-browser`, built for linux/amd64 and linux/arm64. FACT: production nodes and the existing published images are amd64 only (facts-devops §1, §9); developer Macs are arm64.
- TARGET: idle memory in the region measured for the probe image (about 220 MB, probe A) plus Xvnc, openbox and the daemon; start to ready in about a second or two. Both to be measured.

## C3. Paths, ports, configuration

- Data volume `/data`: `profile/`, `downloads/`, `trace/`, `journal/`.
- Sockets: `/run/budeul-browser/agent.sock` (the five tools only) and `/run/budeul-browser/control.sock` (everything). One TCP listener (default port 7310): tools accept the agent token or the control token, everything else needs the control token. Tokens come from environment or files (a Kubernetes Secret in a cluster).
- Settings by environment variable with an optional policy file: screen size, language, time zone, limits (tabs, step and batch time), guard policy per category (`ask`, `allow`, `deny`), strict origins, whether private and loopback hosts may be opened (off by default, on for the fixture tests).
- URL rule for `goto` and `tab new`: only http and https; loopback, private and link-local addresses refused with `blocked_url` unless allowed by configuration.

## C4. Lifecycle of the browser process

- Start: remove stale `Singleton*` files in the profile, start Xvnc, openbox, then Chromium with the pipe. FACT: the lock names hostname and pid; with a stable hostname Chromium clears a stale lock itself, a changed hostname blocks with a dialog; neko and Kernel delete these files before launch (research-platform Q8).
- Crash: restart Chromium, mark every ref dead, answer in-flight calls with `browser_restarted`, emit an event.
- Stop: on SIGTERM the daemon sends `Browser.close` and waits (up to 10 s) before killing. FACT: SIGTERM to Chromium is treated as session ending (quick save, immediate exit) and cookies are flushed every 30 s (research-platform Q8).

## C5. Kubernetes shape (example manifests only in this build)

- One StatefulSet per agent instance, one replica, a volume claim for `/data`, a ClusterIP Service. Sleeping is `replicas: 0`; the volume stays. FACT: StatefulSet per agent and the agent-sandbox project are the two options with per-agent stop and resume under a stable name; agent-sandbox (v1.0.12, Apache-2.0, API v1beta1) deletes the volume with the Sandbox and has no idle auto-suspend (research-platform Q8).
- Security context: non-root, no privilege escalation, all capabilities dropped. Seccomp: FACT the Chromium sandbox needs unprivileged user namespaces (`clone`/`unshare` with namespace flags, `chroot`); containerd's default profile blocks them; default K3s leaves pods unconfined, so it works there; setting `RuntimeDefault` breaks it; a Localhost profile that adds those calls is the hardened route, not yet run (research-platform Q4). The example ships both the unconfined default and the Localhost profile, marked untested on a cluster.
- No `/dev/shm` volume. FACT: Chromium uses `memfd_create` and Debian's launcher adds `--disable-dev-shm-usage` (research-platform Q4).
- Network policy: FACT K3s enforces NetworkPolicy by default through its embedded controller, with a fail-open window while a pod starts (research-platform Q9). Ingress only from the API server to port 7310. Egress: DNS to kube-dns by pod selector; the internet except 10/8, 172.16/12, 192.168/16, 169.254/16. No per-domain rules without another component.
- Resources (starting point, to be measured on an amd64 node): request 500m CPU and 768Mi, limit 2 CPU and 2Gi.
- Graceful stop: termination grace 30 s.
- FACT about today's cluster, for context only: one amd64 node with 2 vCPU and 8 GB, no storage class or stateful workload defined in the repo, Argo CD restricted to Deployment, Service and HTTPRoute, no WebSocket route, and the runtime was destroyed on 2026-12-03 (facts-devops). Fitting browser pods into it (capacity, a volume that survives `terraform destroy`, the Argo allow-list, a WebSocket route) is integration work outside this build.

## C6. Scope of this build

In: the `budeul-browser` repository with the driver, daemon, CLI, MCP over stdio, image, fixture site, tests, live view relay with the built-in viewer, control state machine, help requests, guard and approval tokens, trace, example manifests, QA runs and measured numbers.
Out, each with the contract it will use: the gateway module in the agent-navigator server (daemon control API); the live view panel and approval extras in the web (live WebSocket, preflight facts); the StoneTread `BrowserToolset` and app gate rules (`nb-api` types, part A7 table); MCP over HTTP (same tools, needed only for `McpToolset`); a controller that creates and sleeps pods per instance; file upload and download; script mode; delta observations; computer use; credential vault; cluster changes.

## C7. Open decisions (each has a default this build proceeds with)

1. Live view carried as RFB over the daemon's WebSocket instead of a CDP screencast (changes B6). Default: RFB.
2. Whether to work on hiding CDP automation signals. Default: no. FACT: a self-test page flagged the probe browser only while agent-browser was attached (`isAutomatedWithCDP`); what our driver shows is unmeasured and will be measured in QA; nothing is built to change it. Sign-in, two-factor and CAPTCHA steps are done by a person; CAPTCHA solving is not built.
3. May the agent type into password, one-time-code and card fields. Default: no (`secret_field` is refused).
4. Who may take control and approve. Default: the instance owner only.
5. Repository on GitHub and commits. Default: a local repository `budeul-browser/` in the workspace, nothing committed or pushed until the owner says so.
6. Browser build: Debian chromium, so no Widevine. Default: accept.
7. Later, with the cluster: keeping profiles across `terraform destroy`, and node capacity.

## C8. Milestones (for the implementation plan)

- M0 skeleton: workspace, lints, `nb-api` types and tool schemas, `nb-cdp` transport with fake transport and unit tests, image, daemon that starts Xvnc, openbox and Chromium over the pipe and answers `/healthz` and `/v1/info`, clean stop, build and run scripts, a smoke test. Exit: container up, `/v1/info` shows the Chromium version, idle memory and start time recorded.
- M1 driver: tab model, snapshot (three modes, cache), refs, actions, navigation barrier and settle, find, extract, daemon tool endpoints with scopes and call journal, CLI, MCP over stdio, fixture site, end-to-end tests. Exit: all unit and end-to-end tests pass; snapshot latency measured.
- R1 review: an independent reviewer reads the code cold for bugs, dead code, needless complexity and wasted work on hot paths; findings fixed; tests still pass.
- M2 people: control state machine, help requests, guard, preflight, approval tokens with binding, trace, live relay with the input filter, built-in viewer, events stream. Exit: end-to-end tests for each; a person can watch, take control, and hand back through the viewer.
- R2 review: as R1, plus a pass on the security rules (scopes, filter, secret fields).
- M3 QA and numbers: Haiku 5.5 over the task set through MCP with agent-browser as baseline; latency, per-call overhead and memory measured; Korean text entry and WebGL checked; one final GPT-6 run if credit exists; fixes; the design document's targets replaced by measured numbers.
- M4 wrap-up: example manifests validated offline, README, leftover cleanup.
Working rules: implementers are Opus 5.5 at xhigh effort, the hardest parts (driver core, RFB filter) go to Fable; the main session decides, briefs and verifies; documents are written by Opus at xhigh; no worktrees; no commits or pushes unless the owner says so; no local load tests.
