# Research report: per-agent browser pod (live view, display, computer use, sandbox, WebGL, browser build, locale, K8s shape, network isolation)

Research date 2026-12-03/04. Nothing was installed, built or run; every behaviour statement is from source or docs, not measured.

How far to trust each part:

- **[V]** = I read the source myself.
- **[S+V]** = reported by a subagent and spot-checked by me against the cited source.
- **[S]** = reported by a subagent, not re-read by me.
- I delegated Q4+5, Q6+7 and Q8+9 to three subagents. The Q4+5 and Q8+9 reports reached me by inter-agent message. The Q6+7 report was never delivered, so I researched Q6 and Q7 myself, more narrowly; both are [V].

Source keys:

- **CR158** = `https://raw.githubusercontent.com/chromium/chromium/158.0.8127.107/<path>` (Linux stable is 158.0.8127.107, released 2026-12-01, per chromiumdash)
- **STEEL** = steel-dev/steel-browser @e7e4a475 (v0.5.5-beta, Apache-2.0)
- **NEKO** = m1k1o/neko @0bd47f72 (latest release v3.2.0, 2026-10-15)
- **KI** = onkernel/kernel-images @9b84c9c2
- **ANT** = anthropics/claude-quickstarts @4a4224bd, `computer-use-demo/`
- **NOVNC** = novnc/noVNC @6f686ebc (v1.7.0, 2026-04-28)
- **X11VNC** = LibVNC/x11vnc @e2b726a8 (0.9.17)
- **TIGER** = TigerVNC/tigervnc @5a35119f (v1.16.2, 2026-03-26)
- **SELKIES** = selkies-project/selkies @f69a721f
- **AS** = kubernetes-sigs/agent-sandbox v1.0.12 (commit 4863a629)
- **DEB** = `https://sources.debian.org/data/main/c/chromium/156.0.8078.79-1~deb13u1/debian/<file>`

Clones are under `/private/tmp/claude-501/s/554881358648/scratchpad/research-platform/`.

---

## 1. Live view options

### (a) CDP `Page.startScreencast` + `Input.dispatch*` [V]

- **Parameters:** `format` (jpeg|png), `quality`, `maxWidth`, `maxHeight`, `everyNthFrame`, `maxFramesInFlight` ("Defaults to 3") and `sendLastFrame`. All screencast commands are `experimental`. [CR158 `third_party/blink/public/devtools_protocol/domains/Page.pdl` L1196-1218]
- **Default format is PNG** if omitted, quality 80, encoder in "optimize for speed" mode. [CR158 `content/browser/devtools/protocol/page_handler.cc` L98, L1648-1651]
- **Scope is one tab's compositor output.** The capturer is bound to the frame sink of the tab's RenderWidgetHost, and the command is rejected for non-top-level frames. One screencast per CDP session ("Screencast is already active"). [page_handler.cc L604-607, L1628-1629, L2801-2815]
- **Ack protocol:** each `screencastFrame` carries a `sessionId` that must be answered with `screencastFrameAck`. With `maxFramesInFlight` unacked frames, new frames are dropped; with `sendLastFrame` the latest one is kept and sent on ack. [page_handler.cc L1765-1768, L1870-1947]
- **Frame rate:** frames arrive only when the compositor produces one (damage-driven); minimum capture period is 10 ms. [CR158 `content/browser/devtools/devtools_video_consumer.cc` L24]
- **Cost:** ARGB readback, JPEG/PNG encode on the browser thread pool, base64 inside CDP JSON. [page_handler.cc L551-557, L1950-1975]
- **Visibility:** `screencastVisibilityChanged` fires when the widget is hidden or shown. A hidden tab produces no frames; `Page.bringToFront` and `Emulation.setFocusEmulationEnabled` exist. [Page.pdl L580-581, L1783-1787; CR158 `.../domains/Emulation.pdl` L228-232]
- **Input** is injected into the renderer widget, not the OS: `widget_host->Focus()` then `ForwardMouseEvent` / `ForwardKeyboardEventWithCommands`. The X pointer does not move. [CR158 `content/browser/devtools/protocol/input_handler.cc` L749-799, L1272-1288, L1310]
- **Dialogs:** JS dialogs surface as `Page.javascriptDialogOpening`. File choosers can be intercepted ("native file chooser dialog is not shown", `Page.fileChooserOpened`). [Page.pdl L1314-1339, L1509-1526]
- **Not covered** (inference from the frame-sink binding, not tested): browser UI, permission and password bubbles, HTTP-auth, payment and WebAuthn sheets, print dialogs. `window.open` popups are separate page targets needing their own screencast. `<select>` and date-picker popups being missing is widely reported; unverified here.
- **In practice:** Steel does exactly this: JPEG quality 75, acks throttled to 30/s, and a stop/start workaround to get a final settled frame. [STEEL `api/src/plugins/browser-socket/page-screencast.ts` L6-9, L44-49, L126-130, L147-190; `casting.handler.ts` L287, L309, L324]

### (b) VNC family [V]

- **x11vnc:** GPL-2.0. The README states "The project currently is unmaintained and is looking for a new maintainer"; 0.9.17 (2025-05-01) was the first release since 2019.
  - Options: `-viewonly`, `-viewpasswd`, `-unixsock`, `-localhost`, `-noclipboard`. [X11VNC `README.md` L3-4; `doc/OPTIONS.md` L537, L866, L888, L963, L3397]
  - noVNC's README lists x11vnc/libvncserver as having built-in WebSocket support; I found no mention in the x11vnc tree (unverified).
- **TigerVNC:** GPL-2.0, active. Ships `Xvnc` (X server with built-in VNC), `x0vncserver` (scrapes an existing display) and `w0vncserver` (Wayland). [TIGER `README.rst` L94-95; `unix/`]
  - Server-side input switches `AcceptKeyEvents`, `AcceptPointerEvents`, `AcceptCutText`, `SendCutText`; `-localhost`; view-only passwords. [TIGER `unix/xserver/hw/vnc/Xvnc.man` L75-84, L166, L302; `unix/vncpasswd/vncpasswd.man` L36]
  - Unix socket only: `-rfbunixpath <path>` (socket mode `-rfbunixmode`, default 0600) together with `-rfbport -1` ("Specify -1 to disable listening on a TCP port"). [TIGER `Xvnc.man` L273-286] Read at upstream master; Debian trixie ships 1.15.0, not checked for the same options.
  - No WebSocket code found in `common/` or `unix/`, so a WS-to-TCP bridge is needed.
- **noVNC:** core is MPL-2.0. `viewOnly` is a client-side property; clipboard via the `clipboard` event and `clipboardPasteFrom()`. It "does require WebSockets support", otherwise use websockify (LGPL-3.0, v0.13.0). [NOVNC `LICENSE.txt` L4-11; `docs/API.md` L80-83, L247-251, L339-347; `README.md` L101-108]
- **Debian trixie .deb sizes** (top package only, dependencies not counted): x11vnc 0.75 MB, tigervnc-standalone-server 1.09 MB, tigervnc-scraping-server 0.24 MB, novnc 0.28 MB, python3-websockify 0.05 MB, xvfb 3.2 MB, openbox 0.3 MB, xdotool 0.05 MB, scrot 0.08 MB. [packages.debian.org/trixie]

### (c) neko v3 [V]

- **Licence and shape:** Apache-2.0. A Go server with GStreamer capture and WebRTC, running on Xorg with the `dummy` video driver and a custom `neko` input driver, plus PulseAudio. [NEKO `LICENSE`; `runtime/Dockerfile` L19-33; `runtime/supervisord.conf` L12-36; `runtime/xorg.conf` L14-35]
- **Usable as a component:** kernel-images copies only `/usr/bin/neko` and `neko_drv.so` into its own image, then adds Xorg-dummy, PulseAudio and the GStreamer base/good/bad/ugly sets. neko's docs call `runtime/Dockerfile` "the authoritative reference" for dependencies. [KI `images/chromium-headful/Dockerfile` L165, L273-278, L408-411; NEKO `webpage/docs/developer-guide/build.md` L100]
- **Control is enforced server-side:** per-member profile (`can_host`, `can_watch`, `can_access_clipboard`, ...); control requests are rejected when `!CanHost`. [NEKO `webpage/docs/configuration/authentication.md` L29-37; `server/internal/websocket/handler/control.go` L13-24]
- **Auth:** one member provider at a time (multiuser passwords, file, object, OAuth, noauth), `session.api_token`, cookie or `Authorization` header, and `?usr=&pwd=` for embedding. [authentication.md L92-104, L178, L263, L343, L395, L421-444; `webpage/docs/faq.md` L38-43]
- **Transport:** WebRTC media needs its own reachable port (`webrtc.epr` range, or a single `udpmux`/`tcpmux` port, plus `nat1to1`). It is not carried by an HTTP gateway. A JPEG-over-HTTP "screencast" fallback exists. [NEKO `webpage/docs/configuration/webrtc.md` L227, L257-262; `capture.md` L17, L459-473]

### (d) Selkies [V]

- **Licence:** MPL-2.0, but release builds pull in GPL libx264/x265 via `pixelflux`. [SELKIES `LICENSE`; `docs/licensing.md` L22-33]
- **Transport:** "streams over plain WebSockets by default, with WebRTC available as an opt-in transport". X11 and Wayland; `pip install selkies`; a base container exists. [SELKIES `README.md` L17, L38-40]
- **Auth and roles:** server-side roles `controller`/`viewer` through session tokens provisioned with a master token; the WebSocket endpoint takes the token as a subprotocol. [SELKIES `docs/secure-mode.md` L6-40]
- Image weight was not measured.

### (e) What the named products use

| Product | Live view / take-control | Source |
| --- | --- | --- |
| Browserbase | Per-tab `debuggerUrl` / `debuggerFullscreenUrl` in an iframe ("Each tab has a unique live view url"). Read-only is `style="pointer-events: none;"` on the iframe, i.e. client-side. Technology not named; the field names and per-tab scope point to a DevTools/CDP view (inference). | https://docs.browserbase.com/features/session-live-view |
| Steel | CDP screencast + `Input.dispatch*` over its own WebSocket. Xvfb, no window manager. | STEEL files above; `api/Dockerfile` L66-82 |
| Kernel | neko (WebRTC) on Xorg-dummy + openbox. Read-only with `ENABLE_READONLY_VIEW=true`. | KI `README.md` L135-144; `supervisor/services/{xorg,openbox,neko}.conf` |
| Anchor | Headful: "single URL to view the full chrome view, including the address bar". Read-only by `pointer-events: none` or scoped tokens. Technology not named; the doc images are called `vnc-live-view.png` and `cdp-live-view.png` (a hint only). | https://docs.anchorbrowser.io/advanced/browser-live-view |
| Hyperbrowser | `liveUrl` = `https://app.hyperbrowser.ai/live?token=<TOKEN>` (token lasts 12 h). Server-side `viewOnlyLiveView: true`. Technology not stated. | https://hyperbrowser.ai/docs/sessions/live-view |
| Anthropic reference container | Xvfb + mutter + tint2 + x11vnc (`-forever -shared -nopw`, no auth) + noVNC v1.5.0 / websockify v0.12.0 | ANT `Dockerfile` L10-17, L48, L58-61; `image/x11vnc_startup.sh`; `image/start_all.sh` |

### Comparison

| Option | Licence | Extra processes / size | Latency class (by design, not measured) | Popups, native dialogs, browser UI | Server-side read-only | Auth behind our gateway |
| --- | --- | --- | --- | --- | --- | --- |
| CDP screencast | Chromium's own | none | JPEG frames on WebSocket, damage-driven | No: one tab's content; popups are separate targets | Yes: our relay decides whether to forward `Input.*` | Our WebSocket; CDP stays in-pod |
| x11vnc + noVNC | GPL-2.0 (separate process) + MPL-2.0 JS | x11vnc, plus a WS bridge; about 1 MB of debs before deps | RFB over WS | Yes, whole display | `-viewonly` / `-viewpasswd` | Bind to localhost or unix socket; gateway authenticates and bridges WS to TCP |
| Xvnc + noVNC | GPL-2.0 + MPL-2.0 | Replaces Xvfb (no scraper); WS bridge | RFB over WS | Yes | `AcceptPointerEvents=0`, `AcceptKeyEvents=0`, view-only password | `-rfbunixpath` + `-rfbport -1`, `SecurityTypes None`; gateway authenticates |
| neko v3 | Apache-2.0 | neko + Xorg-dummy + GStreamer sets (+ PulseAudio) | WebRTC video, lowest | Yes | `can_host: false`, enforced | Own member/session model or noauth behind proxy; media needs a UDP/TCP mux port outside the HTTP gateway |
| Selkies | MPL-2.0 (+ GPL x264) | selkies server (Python/Rust) | WebSocket by default, WebRTC opt-in | Yes | `viewer` role tokens | Master token issues session tokens; WS subprotocol token |

**Inference (what the evidence favours for the case described):** the requirement that a person completes native popups, file choosers and separate popup windows rules out CDP screencast as the only take-control path, because by construction it shows one tab's web content and injects input below the OS level. The products that offer "full chrome view" all stream the X display (Kernel with neko, Anthropic with x11vnc/noVNC, apparently Anchor). For one or a few viewers through an authenticated HTTP gateway, an RFB stream bridged over WebSocket is the only display-level option here that needs no extra network path. neko gives lower latency and Apache licensing but needs a media port beside the gateway and a heavier image. x11vnc's unmaintained status favours Xvnc or TigerVNC's scraper if VNC is chosen.

---

## 2. Xvfb vs Xvnc vs Wayland headless

- **Chromium picks the display server itself** [V]: Wayland if only a Wayland socket is reachable, X11 if only X11; with both, `XDG_SESSION_TYPE` decides. With only `DISPLAY` set it runs on X11. [CR158 `ui/linux/display_server_utils.cc` L69-88]
- **Maximising needs a window manager** [V]: `X11Window::Maximize()` ends in a WM-state request, which only a WM fulfils. [CR158 `ui/ozone/platform/x11/x11_window.cc` L771-797] That placement and focus of popup windows also need a WM is consistent with what projects ship; not tested.
- **What the projects run** [V]:
  - Anthropic: Xvfb + mutter + tint2 (ANT `image/start_all.sh`).
  - Kernel headful: Xorg-dummy + openbox; Kernel headless: Xvfb (KI `supervisor/services/`).
  - neko: Xorg-dummy + openbox, Chromium with `--start-maximized --window-position=0,0` (NEKO `apps/chromium/supervisord.conf` L1-12, L27).
  - Steel: Xvfb, no WM (and no display-level view).
  - None of them uses Wayland.
- **Xvnc** is an X server with VNC built in, so it replaces Xvfb plus a scraper. It also accepts client resize requests (`AcceptSetDesktopSize`) and can listen on a Unix socket only (`-rfbunixpath` with `-rfbport -1`). [TIGER `Xvnc.man` L86-88, L273-286]
- **Wayland costs** [V]:
  - xdotool "will not work correctly" on Wayland (jordansissel/xdotool `README.md` L5, L68-72).
  - wayvnc only serves wlroots compositors (any1/wayvnc `README.md` L7-10).
  - The Anthropic toolchain (xdotool, scrot) and kernel-images (`ffmpeg -f x11grab`, xdotool) are X11-only.
- **Unverified:** concrete Chromium-on-Wayland bugs, and Xvfb's RandR resize limits.

**Inference:** X11 is the base every reference project uses and the only one where xdotool, x11grab and VNC scraping all work. Xvfb + small WM is the most trodden path; Xvnc gives the same with one process fewer if VNC is the live view; Xorg-dummy is only needed for neko's input driver. A WM (openbox or mutter) is present in every project that exposes the display to a person.

---

## 3. Computer use on the same display

- **Anthropic reference tool** [V]:
  - Input is `xdotool` (`mousemove --sync`, `click`, `key --`, `type --delay 12`, `getmouselocation`).
  - Screenshot is `gnome-screenshot -p`, else `scrot -p`, then ImageMagick `convert -resize` down to XGA 1024x768 / WXGA 1280x800 / FWXGA 1366x768, with a 2 s settle delay.
  - Image default is `WIDTH=1024 HEIGHT=768`.
  - [ANT `computer_use_demo/tools/computer.py` L18, L56-61, L99-100, L149-215, L232-264; `Dockerfile` L10-17, L105-109]
- **Anthropic docs** (https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool, fetched 2026-12-03, via a summarising fetch):
  - The environment is Xvfb, Mutter, Tint2 and a container.
  - "For general desktop tasks, use 1024x768 or 1280x720; for web applications, use 1280x800 or 1366x768"; "Avoid resolutions above 1920x1080".
  - The API does not downscale and rejects oversized images.
  - Current tool is `computer_toolset_20260801` (17 actions including `zoom`).
  - Human confirmation is advised for financial transactions and consent.
- **OpenAI docs** (https://developers.openai.com/api/docs/guides/tools-computer-use, same caveat):
  - Tool `{ type: "computer" }`; actions click, double_click, drag, move, scroll, keypress, type, wait, screenshot.
  - Examples use Playwright (viewport 1024x768; another says 1440x900) or PyAutoGUI on a desktop.
  - No Docker/Xvfb recipe on the page.
- **kernel-images** [V]: screenshots with `ffmpeg -f x11grab`, input with xdotool. [KI `server/cmd/api/api/computer.go` L99, L227-231, L395-411]
- **xdotool mechanics** [V]: it uses XTEST when no window is targeted and `XSendEvent` when one is (many applications ignore those). neko uses XTest directly. [xdotool `xdotool.pod` L95-97, L1067-1081; NEKO `server/pkg/xorg/xorg.c` L5-18, L95-112]
- **CDP vs X-level input** (code-based; not tested):
  - CDP input never moves the X pointer and focuses the renderer widget itself, so `xdotool getmouselocation` and the pointer drawn in a VNC/WebRTC view will not reflect CDP clicks.
  - X-level input goes wherever the pointer and X focus are, so it needs the right window raised (a WM matters).
  - X-level screenshots show browser UI and popups that `Page.captureScreenshot` does not.
  - A human in the live view and an agent using XTEST share one pointer; nothing arbitrates.

---

## 4. Chromium sandbox in a container (no `--no-sandbox`)

- **Selection order at start-up** [S+V]:
  1. `--no-sandbox` returns early.
  2. Running as root without it exits.
  3. Namespace sandbox, if `Credentials::CanCreateProcessInNewUserNS()`.
  4. Else the setuid helper.
  5. Else fatal "No usable sandbox!".
  [CR158 `content/browser/zygote_host/zygote_host_impl_linux.cc` L102-157]
- **What the namespace sandbox needs** [S]: `clone`/`unshare` with `CLONE_NEWUSER|NEWPID|NEWNET` and `chroot`; no capability. [CR158 `sandbox/linux/services/credentials.cc` L266-319; `namespace_sandbox.cc` L142-219]
- **containerd's default seccomp profile blocks it** [S+V]: `clone` with namespace flags and `unshare` are allowed only with CAP_SYS_ADMIN, `clone3` returns ENOSYS, and `chroot` needs CAP_SYS_CHROOT (so `drop: ALL` removes it). Docker's default is the same. [containerd v2.3.7 `contrib/seccomp/seccomp_default.go` L692-734, L821-862]
- **Why `SYS_ADMIN` "works"** [S]: it changes the generated profile. It is forbidden by Pod Security baseline and forces `allowPrivilegeEscalation` to true.
- **Kubernetes default** [S+V]: "Otherwise, the default is `Unconfined`" unless `seccompProfile` or kubelet `--seccomp-default` is set. [kubernetes/website `content/en/docs/tutorials/security/seccomp.md` L169-173]
- **K3s does not enable seccomp-default** [S] (CIS 4.2.14 is WARN in k3s-io/docs `docs/security/self-assessment-2.0.md` L2749-2757). So on default K3s the sandbox is not blocked by seccomp today; `RuntimeDefault` would block it.
- **Hardened route** [S, not run]: a `Localhost` profile under `/var/lib/kubelet/seccomp` that is the runtime default plus `clone` (namespace flags), `unshare` and `chroot`.
  - It must be in OCI format. Docker-format JSON (jessfraz `chrome.json` from 2016, Playwright's `seccomp_profile.json`) has `includes`/`archMap`/singular `name` fields that containerd drops silently.
  - It is compatible with `allowPrivilegeEscalation: false` and `drop: ["ALL"]` (reasoned, not run).
- **Other blockers** [S]: Ubuntu 23.10+/24.04 nodes restrict unprivileged user namespaces through AppArmor (`kernel.apparmor_restrict_unprivileged_userns`); `user.max_user_namespaces` must be above 0; Debian's `kernel.unprivileged_userns_clone` defaults to 1.
- **Setuid helper on Debian** [S+V]: it lives in a separate `chromium-sandbox` package, and `chromium` no longer depends on or recommends it ("stop recommending chromium-sandbox (closes: #1135653)"). [DEB `control` L107-134, L219; `changelog` L1379] It also cannot work under `allowPrivilegeEscalation: false` (no_new_privs) [S].
- **`hostUsers: false`** [S]: stable in 1.36, does not by itself unblock the sandbox.
- **Published advice** [S]:
  - Puppeteer: sandbox "strongly discouraged" to disable; its image needs `--cap-add=SYS_ADMIN`.
  - Playwright docs: recommend a non-root user plus its seccomp profile for crawling.
  - Playwright itself launches with `--no-sandbox` unless `chromiumSandbox: true`.
  - kernel-images runs `--privileged`.
  - neko's Chromium uses `--no-sandbox` [V, NEKO `apps/chromium/supervisord.conf`].
- **/dev/shm** [S+V]:
  - `--disable-dev-shm-usage` only moves shared-memory files to a temp dir. [CR158 `base/base_switches.h` L148-153]
  - Chromium now uses `memfd_create` for shared memory, with /dev/shm only as fallback. [CR158 `base/memory/platform_shared_memory_region_posix.cc` L82-110, L307] The agent dates this to M154.
  - Debian's launcher adds `--disable-dev-shm-usage` when /dev/shm has under about 3.8 GB free [S, DEB `etc/dev-shm`].
  - A memory-backed `emptyDir` counts against the container memory limit [S].
- **Memory guidance** [S]: no Chromium per-tab figure exists. Operator numbers: Selenium Grid chart 1Gi request / 2Gi limit per Chrome node; kernel-images "requires at least 8gb"; Browserless (vendor claim) 2 CPU / 4 GB for 5-10 concurrent sessions.

---

## 5. WebGL without a GPU

- **Software GL needs an explicit opt-in** [S+V]: it is allowed only with `--enable-unsafe-swiftshader` or `--use-angle=swiftshader` / `swiftshader-webgl`. [CR158 `ui/gl/gl_features.cc` L286-303]
- **Documented combinations** [S]: `--use-gl=angle --use-angle=swiftshader` (everything), or `--use-gl=angle --use-angle=swiftshader-webgl --enable-unsafe-swiftshader` (WebGL only). `--disable-software-rasterizer` must be absent. [CR158 `docs/gpu/swiftshader.md` L32-38]
- **Headless differs from headful** [S+V]: `--headless` on Linux adds `--use-angle=swiftshader-webgl` automatically. [CR158 `chrome/browser/headless/headless_mode_init.cc` L96-114] "Works in headless" says nothing about the headful image.
- **Deprecation state** [S]: the automatic SwiftShader fallback flag was on by default through M143, off from M144, and removed at M158; SwiftShader stays available by flag. (ChromeStatus 5166674414927872; blink-dev thread; tag bisect of `gl_features.cc`.)
- **Invalid flags** [S]: `--use-gl=swiftshader`, `--use-gl=egl`, `--use-gl=desktop` and `--enable-webgl` do not exist on X11 at M156/M158.
- **llvmpipe** [S]: on the GPU blocklist and "currently untested" per the Chromium GPU team.
- **Debian ships the needed pieces** [S]: `chromium-common` contains `libvk_swiftshader.so`, `vk_swiftshader_icd.json` and `libvulkan.so.1`. The measured "no WebGL" is explained by the missing opt-in flag, not missing libraries. Not run.

---

## 6. Browser choice and redistribution [V unless noted]

- **Chrome's cadence has changed:** a new stable milestone ships every two weeks (152 on 08-25, 153 on 09-08, 154 on 09-22, 155 on 10-06, 156 on 10-20, 157 on 11-03, 158 on 11-17). [chromiumdash `fetch_releases?channel=Stable&platform=Linux`]
- **Debian is on M156, two milestones behind stable:**
  - trixie has 156.0.8078.79-1~deb13u1; the latest DSA (2026-11-27) fixes 156.0.8078.114-1~deb13u1; unstable has 156.0.8078.114-1; bookworm has 150.0.7871.100.
  - Architectures in trixie: amd64, arm64, i386, ppc64el (armhf lags at 150).
  - [api.ftp-master.debian.org madison; lists.debian.org/debian-security-announce/2026]
- **How fast Debian follows:**
  - Through M156, DSAs followed each stable release by 1 to 6 days (e.g. 154.0.8037.57: 09-22 then 09-25; 155.0.8059.39: 10-06 then 10-12; 156.0.8078.47: 10-20 then 10-22).
  - Since then Debian's versions match the Extended channel for 156 (.108 on 11-17, DSA 11-23; .114 on 11-23, DSA 11-27). M157 and M158 were not packaged as of 12-03.
  - Whether this is policy is unverified; I found no changelog statement, and the Extended data I pulled is the Windows row.
- **Debian build flags:** `proprietary_codecs=true`, `ffmpeg_branding="Chrome"`, `enable_widevine=true`, `is_official_build=true`. [DEB `rules` L172, L182-183, L190]
- **Widevine on Debian** is not shipped and its component download is patched out. The README says to obtain it from Google and place it in `~/.config/chromium/WidevineCdm/` or `/usr/lib/chromium/WidevineCdm/`. [DEB `README.debian` L52-57; `patches/series` L14, L51]
- **Google Chrome .deb now exists for arm64:** `google-chrome-stable 158.0.8127.107-1` for both amd64 and arm64; the repo `Release` says `Architectures: amd64 arm64`. [https://dl.google.com/linux/chrome/deb/dists/stable/]
- **Google's terms:**
  - Chrome's Additional Terms (last modified 2025-09-30) have no redistribution clause.
  - They incorporate the Google Terms of Service (effective 2026-07-30): "You may not copy, modify, distribute, sell, or lease any part of our services or software."
  - They carry the AVC notice "FOR THE PERSONAL USE OF A CONSUMER".
  - Container images are not mentioned.
  - [google.com/intl/en/chrome/terms; policies.google.com/terms]
  - This is what the text says, not legal advice. neko and Selenium-style images download the .deb at build time rather than claiming a licence [NEKO `apps/google-chrome/Dockerfile` L16-19].
- **Chrome for Testing:**
  - "created purely for browser automation and testing purposes", "without auto-update", "should only be used to consume trustworthy content". [developer.chrome.com/blog/chrome-for-testing]
  - Platforms include `linux-arm64` "since v153.0.8001.0". [GoogleChromeLabs/chrome-for-testing `README.md` L32]
  - By build config it has proprietary codecs and bundles Widevine. [CR158 `build/config/features.gni` L31-32; `third_party/widevine/cdm/widevine.gni` L14, L26-28, L48-49] Not verified by unpacking.
  - No licence statement found.
  - kernel-images ships it, pinned to 155.0.8059.84 linux64. [KI `images/chromium-headful/Dockerfile` L312-317]
- **Others:**
  - Playwright's bundled Chromium is an open-source build that "does not have all the codecs". [microsoft/playwright `docs/src/browsers.md` L339, L571-574]
  - ungoogled-chromium binaries are "contributor binaries" whose "authenticity cannot be guaranteed". [its `README.md` L120-126]
  - Ubuntu's `chromium-browser` is a snap transitional package (`1snap1-0ubuntu2`). [packages.ubuntu.com/noble/chromium-browser]

| Build | Redistribution | amd64 / arm64 | Updates | H.264/AAC | Widevine |
| --- | --- | --- | --- | --- | --- |
| Debian `chromium` | Open-source licences; in Debian main | yes / yes | DSA 1-6 days after upstream; currently on M156 (Extended line) | yes (build flags) | not shipped; manual drop-in |
| Google Chrome .deb | Google ToS: no copy/distribute | yes / yes | Google apt repo, 2-week milestones | yes | bundled (build config) |
| Chrome for Testing | No stated licence; "testing purposes" | yes / yes (since 153) | none; pin a version | yes (build config) | bundled (build config) |
| Playwright Chromium | Open source | unverified | with Playwright releases | reduced | unverified |
| ungoogled-chromium | BSD; third-party binaries | unverified | contributor-dependent | unverified | unverified |

---

## 7. Locale, time zone, fonts [V]

- **UI locale resolution:** the `--lang` value is tried first, then `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG` in that order, then `en-US`. A candidate is accepted only if its localisation data exists on disk. [CR158 `ui/base/l10n/l10n_util.cc` L149-160, L210-243]
- **Debian's `chromium` ships only `en-US.pak`.** The other 50 locales, including `ko`, are in the separate `chromium-l10n` package, which is only a Suggests. Without it `--lang=ko` and `LANG=ko_KR.UTF-8` both fall back to en-US. This matches the measured en-US. [DEB `chromium-common.install`; `chromium-l10n.install`; `control` L135-149; `rules` L279, L288]
- **`navigator.languages` and `Accept-Language`** come from the pref `intl.accept_languages`, whose default is the UI locale's own string. So the right UI locale gives a Korean default, and the pref can be set explicitly in `Default/Preferences`. `intl.selected_languages` and `intl.forced_languages` also exist. [CR158 `components/language/core/browser/language_prefs.cc` L32-33; `pref_names.h` L16-22]
- **`--accept-lang`:** I did not find it in the three switch files I checked (unverified whether it survives elsewhere).
- **Accept-Language reduction:** the single-language reduction is off by default at M158; a 10-language cap is on. [CR158 `services/network/public/cpp/features.cc` L193-216]
- **Time zone:** ICU reads `TZ` first, then `/etc/localtime`. [unicode-org/icu `icu4c/source/common/putil.cpp` L702-707, L1191] That Chromium's bundled ICU behaves the same is assumed. `tzdata` in trixie is 2026f.
- **Fonts in trixie** (.deb sizes):

  | Package | Size |
  | --- | --- |
  | `fonts-noto-cjk` | 54.1 MB |
  | `fonts-noto-cjk-extra` | 127.9 MB |
  | `fonts-nanum` | 9.8 MB |
  | `fonts-noto-color-emoji` | 9.6 MB |
  | `fonts-unfonts-core` | 14.1 MB |
  | `fonts-liberation` | 1.4 MB |
  | `chromium-l10n` | 8.5 MB |

- **What others install:**
  - kernel-images: `fonts-noto-cjk`, `fonts-nanum`, `fonts-noto-color-emoji`, `fonts-liberation` (KI Dockerfile L223-229).
  - neko: `fonts-unfonts-core` and `fonts-noto-color-emoji` (NEKO `runtime/Dockerfile` L68-79).
  - Steel and Playwright's Debian 13 dependency list: no Korean font at all (STEEL `api/Dockerfile` L66-72; playwright `nativeDeps.ts`).
- **Unverified:** fontconfig picking KR rather than JP glyphs from Noto CJK by locale, aliasing of Malgun Gothic / Apple SD Gothic Neo, whether the system locale `ko_KR.UTF-8` must be generated, policy-based language settings, and `Emulation.setLocaleOverride` / `setTimezoneOverride` limits.

---

## 8. One pod per agent with a persistent volume

| Option | Stable identity | Storage | Stop / resume | Node failure | Notes |
| --- | --- | --- | --- | --- | --- |
| (a) StatefulSet per agent | `<name>-0`, stable | `volumeClaimTemplates`; PVC kept on scale-down and delete by default (`Retain`/`Retain`) | `replicas` 0/1 | Recreated once the old Pod object is gone; stuck Terminating on a hard-down node | GA API, one object set per agent |
| (b) One StatefulSet, many replicas | `<name>-<ordinal>` | same | Not per agent: only the highest ordinals can be removed | same | One template for all agents |
| (c) Bare Pod + PVC, own controller | Whatever name we reuse | Manual | Delete Pod, keep PVC | None: "Pods are only scheduled once"; `kubectl drain` needs `--force` | Image is one of the few mutable Pod fields |
| (d) agent-sandbox v1.0.12 | Pod name = Sandbox name; headless Service only if `service: true` | `volumeClaimTemplates`, PVCs owned by the Sandbox and deleted with it | `spec.operatingMode: Suspended`/`Running`; `lifecycle.shutdownTime` | Recreates a missing Pod under the same name | Extra controller; API `v1beta1` under `x-k8s.io` |

Rows (a) to (c) are [S] from kubernetes.io docs (`concepts/workloads/controllers/statefulset.md`, `concepts/workloads/pods/pod-lifecycle.md`, `concepts/cluster-administration/node-shutdown.md`). Row (d) is [S+V].

**agent-sandbox details**
- **Project** [S+V]: Apache-2.0, SIG Apps. v1.0.12 was released 2026-11-20 with roughly weekly patch releases since v1.0.0 (2026-08-28). `Sandbox` is in `agents.x-k8s.io/v1beta1`; `SandboxTemplate`, `SandboxClaim`, `SandboxWarmPool` are in `extensions.agents.x-k8s.io/v1beta1`. No K3s blocker was found (Kubernetes 1.25 or later; gVisor/Kata optional). [AS `api/v1beta1/sandbox_types.go` L247-257]
- **Missing features** [S]: idle auto-suspend, auto-resume and scale-to-zero are "Planned" (AS `roadmap.md`); memory snapshots are GKE-only.
- **Warm pools** [S+V]: a claim with `volumeClaimTemplates` "forces a cold start", so warm pools do not help per-agent volumes. [AS `extensions/api/v1beta1/sandboxclaim_types.go` L140]
- **Default template NetworkPolicy** [S+V]: allows internet egress except 10/8, 172.16/12, 192.168/16, 169.254/16 and IPv6 ULA/link-local; "intentionally blocks internal cluster DNS"; sets pod DNS to 8.8.8.8 / 1.1.1.1 and `automountServiceAccountToken: false`. This applies only on the template/claim path, not to a bare `Sandbox`. [AS `extensions/controllers/sandboxtemplate_controller.go` L228-247; `utils.go` L28-45]

**Storage on K3s** [S]: the default `local-path` class pins the pod to the node and ignores the requested capacity (rancher/local-path-provisioner README). Recovery from node loss is decided by the storage class, not by which of (a) to (d) is chosen.

**Chromium profile behaviour**
- **Lock files** [S+V]: `SingletonLock` is a symlink to `<hostname>-<pid>`.
  - A lock from a different hostname gives the "profile in use on another computer" dialog and `PROFILE_IN_USE`.
  - The same hostname with a dead PID is treated as an orphaned lock and removed by Chromium itself.
  - [CR158 `chrome/browser/process_singleton_posix.cc` L826-848]
  - So a stable pod hostname matters. neko's `chromium-unlock` wrapper removes the three `Singleton*` files when the host differs or the PID is dead [V, NEKO `runtime/chromium-unlock`]; kernel-images deletes them unconditionally [S].
- **SIGTERM is not the graceful path** [S+V]: SIGINT and SIGHUP run a normal exit; SIGTERM runs `chrome::SessionEnding()`, a time-limited save followed by immediate process exit. [CR158 `chrome/browser/chrome_browser_main_posix.cc` L94-118] Kubernetes sends TERM to PID 1 after `preStop`, with a 30 s default grace period [S].
- **Graceful paths:** CDP `Browser.close` or SIGINT, done from a `preStop` hook, is what the code points to [S]. A PID 1 that forwards signals (tini) is used by Steel [V, STEEL `api/Dockerfile` L102].
- **Cookies** [S+V]: flushed every 30 s or 512 operations. [CR158 `net/extras/sqlite/sqlite_persistent_cookie_store.cc` L1237-1239] Session cookies survive a restart only with "continue where you left off" / `--restore-last-session`, or after a crash-type exit [S].
- **Crash bubble** [S+V]: `--hide-crash-restore-bubble` exists at M158; `--disable-session-crashed-bubble` does not. [CR158 `chrome/common/chrome_switches.h` L414, L661]

**Inference:** only (a) and (d) give per-agent stop/resume with a stable pod name out of the box. (d) matches the lifecycle most literally, at the cost of a beta API, an extra controller and PVC deletion tied to Sandbox deletion; its warm pools and snapshots add nothing here. (a) gives the same with GA APIs and explicit PVC retention. (b) cannot stop or delete an arbitrary agent. (c) moves recreate, drain and failure handling into our controller.

---

## 9. Network isolation on K3s

- **K3s enforces NetworkPolicy by default** [S+V]. Current stable is v1.37.2+k3s1. It embeds kube-router's netpol controller, independent of the flannel backend, using iptables + ipset (`UseNftablesForNetpol = false`); disable with `--disable-network-policy`. [k3s-io/k3s v1.37.2+k3s1 `pkg/agent/netpol/netpol.go` L119-143; k3s-io/docs `docs/networking/networking-services.md` L131-140; update.k3s.io channels]
- **Fail-open at pod start** [S+V]: K3s hardcodes `NetPolDefaultDeny = false` (netpol.go L123). Policies are applied asynchronously after pod creation, and connections opened in that window persist [S, kube-router `docs/troubleshoot.md`].
- **Other limits** [S, from kube-router code, not run]:
  - `hostNetwork` pods are ignored.
  - Traffic from the pod's own node is always accepted.
  - Egress policy also applies to pod-to-node traffic.
  - An IPv6 `::/0` block is rewritten in a way that appears to leave `fd00::/8` allowed despite an `except fc00::/7`.
- **Practical egress control** [S]:
  - Default-deny, plus `ipBlock 0.0.0.0/0` with `except` for 10.42.0.0/16 (pods), 10.43.0.0/16 (services), node/VPC ranges, 169.254.0.0/16 and RFC1918.
  - Allow DNS by namespace + pod selector (`kube-system`, `k8s-app: kube-dns`), not by the 10.43.0.10 service IP, because filtering happens after DNAT (inference).
  - Node IPs outside RFC1918 must be added to `except` by hand.
- **No FQDN rules** in standard NetworkPolicy; Cilium has `toFQDNs`, open-source Calico does not, and kube-router implements neither AdminNetworkPolicy nor its successor `ClusterNetworkPolicy` [S]. An egress proxy is the CNI-independent alternative (pattern, not verified against a product).
- **Example manifest** [S; runtime behaviour unverified]. Names, labels, the caller namespace and port 8080 are placeholders.

```yaml
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: agent-browser-isolation
  namespace: agents
spec:
  podSelector:
    matchLabels:
      app.kubernetes.io/component: agent-browser
  policyTypes: [Ingress, Egress]
  ingress:
  - from:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: platform
      podSelector:
        matchLabels:
          app.kubernetes.io/name: api-server
    ports:
    - protocol: TCP
      port: 8080
  egress:
  - to:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: kube-system
      podSelector:
        matchLabels:
          k8s-app: kube-dns
    ports:
    - protocol: UDP
      port: 53
    - protocol: TCP
      port: 53
  - to:
    - ipBlock:
        cidr: 0.0.0.0/0
        except:
        - 10.0.0.0/8        # covers 10.42.0.0/16 pods, 10.43.0.0/16 services
        - 172.16.0.0/12
        - 192.168.0.0/16
        - 169.254.0.0/16    # link-local, cloud metadata
        # add node / VPC ranges that are not RFC1918
```

---

## Surprises

1. Debian's `chromium` ships only `en-US.pak`; without `chromium-l10n` neither `--lang` nor `LANG` can give Korean. This, not a flag, explains the en-US measurement.
2. Chrome now releases a milestone every two weeks, and Debian trixie is on M156 while stable is M158, apparently following the Extended line.
3. Official Google Chrome for Linux arm64 exists in Google's apt repo, and Chrome for Testing has `linux-arm64` since 153.
4. Headless gets SwiftShader WebGL automatically; headful on X11 does not, and the fallback flag is gone at M158. The missing opt-in flag, not missing libraries, explains "no WebGL".
5. On default K3s pods are seccomp-Unconfined, so Chromium's namespace sandbox is probably not blocked today. Turning on `RuntimeDefault`, the usual hardening step, is what breaks it.
6. Debian's `chromium` no longer pulls in the setuid sandbox helper.
7. The widely copied `chrome.json` and Playwright seccomp profiles are Docker-format and are silently mis-parsed as Kubernetes Localhost profiles.
8. /dev/shm sizing is largely moot: Chromium uses `memfd_create`, and Debian's launcher adds `--disable-dev-shm-usage` itself.
9. Chromium treats SIGTERM as "session ending" and exits immediately after a time-limited save; SIGINT or `Browser.close` is the clean path.
10. With a stable hostname Chromium clears a stale `SingletonLock` itself; the blocking dialog needs a hostname change.
11. agent-sandbox is "1.0" but serves only `v1beta1`, has no idle suspend, and its warm pools cannot be combined with per-agent volumes.
12. K3s' embedded policy controller fails open during pod start and K3s exposes no switch for that.
13. x11vnc, used in Anthropic's reference container (with `-nopw`), declares itself unmaintained.
14. Playwright, often cited for sandbox advice, launches Chromium with `--no-sandbox` by default; kernel-images runs `--privileged`; neko's Chromium uses `--no-sandbox`.

## Not verified (beyond what is marked inline)

- All latency classes and image sizes with dependencies.
- The underlying technology of Browserbase, Anchor and Hyperbrowser live views.
- Whether the Anthropic and OpenAI doc summaries are word-exact (they came through a summarising fetch).
- Widevine availability for Linux arm64 in practice.
- Everything marked [S] without +V.
- Q6/Q7 depth is narrower than the brief because that subagent's report was not delivered.
