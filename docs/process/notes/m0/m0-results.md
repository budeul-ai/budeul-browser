# M0 results

Measured 2026-12-04 on the owner's Mac. Every number below has its method and n. The script is
`dev/smoke.sh` in this repository. A run builds the image, runs the checks in a throwaway
container, and removes the container and its volume. Results are from its last full run (build plus checks, exit 0); two earlier runs of the same checks gave the same picture.

## Environment

- Host: Apple M4 Pro, 24 GB, macOS. podman 6.2.1 client, 5.8.2 server; podman machine with
  5 CPUs and 11.4 GiB. The VM's root filesystem had 18 GB free, not the 4.5 GB the plan
  assumes.
- Image `localhost/nodeul-browser:dev`, linux/arm64, 1.26 GB:
  - Debian trixie-slim base: 103 MB.
  - apt layer: 1.15 GB, of which `/usr/lib/chromium` is 495 MB, fonts 153 MB and python3.13
    29 MB.
  - The two binaries: 2.5 MB.
- Package versions: chromium 156.0.8078.114-1~deb13u1, tigervnc-standalone-server
  1.15.0+dfsg-2.1~deb13u1, openbox 3.6.1-12+b2, tini 0.19.0-3+b8.
- Binaries, static, stripped, fat LTO:

  | Target | nodeul-browserd | nodeul-browser |
  | --- | --- | --- |
  | aarch64-unknown-linux-musl | 1,478,544 bytes | 1,035,360 bytes |
  | x86_64-unknown-linux-musl (static-pie) | 1,661,928 bytes | 1,181,864 bytes |

## Exit criteria

| Check | Result | Method, n |
| --- | --- | --- |
| `/v1/info` shows Chromium's version | `Chrome/156.0.8078.114`, protocol 1.3 | smoke, every run |
| `podman run` to `/healthz` answering | 151, 130, 134 ms | smoke polls every ~20 ms (each poll also runs curl and perl), n=3 |
| `podman run` to `/v1/info` saying `running` | 450, 371, 393 ms; later starts with restored tabs: 385, 397 ms | same, n=3 (+2) |
| Daemon start to browser ready, by the daemon's clock | 294, 240, 243 ms | `daemon.uptime_ms - browser.uptime_ms` from the first `running` answer, n=3 |
| Container memory 20 s after ready | 256.4, 256.4, 259.3 MB | `podman stats --no-stream`, MemUsage, n=3 |
| Same, anonymous memory only | 207, 207, 210 MiB | `anon` in the container's `memory.stat`, n=3 |
| Daemon RSS 20 s after ready | 1608, 1608, 1540 kB; one thread | `VmRSS` and `Threads` in `/proc/<pid>/status`, n=3 |
| Other processes 20 s after ready | Xvnc 26 MiB RSS, openbox 21 MiB RSS, Chromium 464-468 MiB PSS over 13 processes | `smaps_rollup` and `status`, n=3 |
| TCP listeners | only 7310 (no CDP port, no VNC 5900, no X11 6000) | state `0A` in `/proc/net/tcp` and `tcp6` |
| Chromium sandbox | uid 1000; no `--no-sandbox`; chrome://sandbox: "Layer 1 Sandbox: Namespace", PID and network namespaces, Seccomp-BPF, "adequately sandboxed" | `/proc/<pid>/status`, cmdline, the page text over CDP |
| Language | `navigator.language` `ko-KR`; `languages` `["ko-KR","ko","en-US","en"]`; the UI is Korean ("새 탭") | `Runtime.evaluate` on about:blank; VNC screenshot |
| Time zone | `Intl...timeZone` `Asia/Seoul`; `Date` says "GMT+0900 (한국 표준시)" | `Runtime.evaluate` |
| WebGL | WebGL 1 and 2 work: "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (LLVM 16.0.0) ...), SwiftShader driver)" | `Runtime.evaluate` with `WEBGL_debug_renderer_info` |
| `navigator.webdriver` | **true** (see finding 1) | `Runtime.evaluate` |
| Fonts | `fc-list :lang=ko` lists 23 families (Noto Sans/Serif CJK, Nanum); Noto Color Emoji is installed | `podman exec fc-list` |
| Window | `maximized` 1280x800; tab strip and address bar visible, no window decoration, no infobar | `Browser.getWindowForTarget`; VNC screenshot, n=2 |
| Managed policy | all 15 policies applied, `RestoreOnStartup` 1 among them | chrome://policy rows over CDP |
| Clean stop | `podman stop` 203, 197, 216, 230 ms, exit code 0 every time; `Browser.close` to exit 41 ms; daemon shutdown 44 ms | timed around `podman stop --time 30`, n=4; daemon log |
| Chromium killed (SIGKILL inside the container) | `/v1/info` shows `running`, restarts 1, new pid after 781 ms; that includes the 500 ms first backoff | polled every ~20 ms; also 737 and 741 ms in the earlier runs, n=3 |

The design's target was about 220 MB idle for the probe's browser plus Xvnc, openbox and the
daemon. This container's cgroup holds 256-259 MB, with 207-210 MiB anonymous; the rest is
page cache.

Do not add up per-process PSS to get the container's memory. It counts the file-backed pages
of the Chromium binary and fonts, which the cgroup does not always hold. The sum is 496 MiB,
larger than the cgroup.

## Cookies and tabs across restarts (coordinator's addition)

- **Setup.** `RestoreOnStartup: 1` is in the managed policy, and `--hide-crash-restore-bubble`
  stays.
- **Cookies.** Set with `Storage.setCookies` on `http://smoke.nodeul-browser.test/`:
  - persistent: `expires` one day ahead;
  - session: no expiry.
- **Restart.** After each stop, a new container on the same volume, with a new hostname, so
  the profile locks are stale and get removed.

| Stop | Persistent cookie | Session cookie | Method, n |
| --- | --- | --- | --- |
| Clean: `podman stop`, SIGTERM, daemon sends `Browser.close` | survives | survives | smoke, n=3 runs |
| `podman kill -s KILL`, 35 s after setting | survives | survives | smoke, n=3 runs |
| `podman kill -s KILL`, 3 s after setting (extra case) | **lost** | **lost** | by hand, n=1 |

So both kinds survive a restart once they have reached disk. A kill inside Chromium's 30 s
cookie flush window loses them. In Kubernetes that means an OOM kill or a node loss right
after a person signs in; a normal pod stop is the clean path.

Tabs:

- **What comes back.** Restoring the last session reopened every tab, each time:
  - smoke: 2 of 2 (the new-tab page and an http page) after a clean stop, after a kill, and
    after Chromium was killed and restarted by the daemon;
  - by hand: 3 of 3 after a kill only 3 s after the third tab opened. The session file is
    written sooner than the cookies.
- **Attachment.**
  - Before `Target.setAutoAttach` was added, `Target.getTargets` showed every restored tab
    with `attached=false`.
  - With it (design §5.1, now in the daemon), every restored tab shows `attached=true`; smoke
    checks this after each restart.
- **Window.** VNC screenshots after the first start and after a kill-restart show the window
  maximised with its tab strip and address bar, no "Restore pages?" bubble, and no infobar.
  The restored tabs are simply there.
- **Start URL.** The daemon passes none: with session restore, a URL on the command line
  would open in addition to the restored tabs.

## Decisions taken in M0

- **Chromium launch: the real binary `/usr/lib/chromium/chromium`, not `/usr/bin/chromium`.**
  - The wrapper is a sh script that ends with `exec`, so fds 3 and 4 would survive it.
  - The reasons are an exact, known flag set and no shell in the launch path.
  - What the wrapper adds, from `/usr/bin/chromium` and `/etc/chromium.d/*` in the image:
    - CPU feature checks (sse3, neon);
    - removal of crash dumps older than 30 days;
    - `CHROME_WRAPPER`, `CHROME_DESKTOP` and `CHROME_VERSION_EXTRA`;
    - `GOOGLE_API_KEY`, `GOOGLE_DEFAULT_CLIENT_ID` and `GOOGLE_DEFAULT_CLIENT_SECRET`;
    - the flags `--show-component-extension-options --enable-gpu-rasterization
      --no-default-browser-check --disable-pings --media-router=0 --enable-remote-extensions
      --load-extension=` (empty: there are no extensions);
    - `--disable-dev-shm-usage` when `/dev/shm` has less than 3.8 GB, which is always the
      case in a container.
  - The daemon now passes `--disable-dev-shm-usage` itself, which spec C §C5 relied on the
    wrapper for.
  - The API keys are not built into the binary: `grep` finds none. See finding 2.
- **Xvnc flags, verified against Debian trixie's TigerVNC 1.15.0.**
  - `-help` lists `-displayfd`, `-rfbunixpath`, `-rfbunixmode` (default 0600), `-rfbport`,
    `-SecurityTypes` and `-nolisten`.
  - The daemon runs `-displayfd 3 -geometry 1280x800 -depth 24 -rfbport -1 -SecurityTypes
    None -rfbunixpath /run/nodeul-browser/vnc.sock -rfbunixmode 0600 -nolisten tcp`.
  - Behaviour matches: the display number arrives on the fd, the socket is mode 0600, and
    there is no TCP listener.
  - An RFB 3.8 client with security type None reads the 1280x800 frame through the socket.
- **Startup sequence.** `Browser.getVersion`, then on the browser session
  `Target.setAutoAttach {autoAttach: true, waitForDebuggerOnStart: true, flatten: true}`, as
  design §5.1 and the plan's M0 checklist say. A daemon task sends
  `Runtime.runIfWaitingForDebugger` to each new target that waits. M1's tab model takes this
  over. The extra round trip costs about 40 ms of start time (205 to 245 ms on the daemon's
  clock).

## Findings for the design and the owner

1. **`navigator.webdriver` is true, and the pipe is the cause.**
   - A/B with the same profile flags in the same container, n=1 each:
     - `--remote-debugging-port` gives `false`;
     - `--remote-debugging-pipe` gives `true`.
   - So the transport chosen in B2/§5.1 shows the main automation signal to every page.
     Spec C7.2 assumed nothing built would change automation signals.
   - This matters for the goal of signed-in Naver, Kakao and Instagram sessions.
   - The options are for the owner:
     - accept it;
     - use a loopback debugging port inside the pod, which breaks "no CDP port" and needs
       its own isolation;
     - use `--disable-blink-features=AutomationControlled`, which is a hiding flag the spec
       rules out.
   - Nothing was changed.
2. **Safe Browsing protected nothing in the first 7 minutes, with or without API keys.**
   - Launching the real binary drops the Google API keys that Debian's wrapper exports.
     They are not built into the binary.
   - A/B, n=1 each, both started the same minute on fresh profiles:
     - the dev container as built, without keys;
     - the same image with `/etc/chromium.d/apikeys` sourced inside the container before
       the daemon starts. The values never left the container, and the browser process had
       the three variables.
   - In both, after 7 minutes:
     - `/data/profile/Safe Browsing/` was still empty, while other components (certificate
       revocation, PKI metadata, subresource filter and more) had downloaded;
     - Google's test page `testsafebrowsing.appspot.com/s/phishing.html` loaded with no
       warning.
   - The binary does contain the Safe Browsing endpoints (`safebrowsing.googleapis.com`,
     `v5/hashLists`).
   - The cause is not found. chrome://safe-browsing is one of the internal pages Chromium
     turns off by default.
   - For an agent that follows links this is a real gap. It belongs in M3: run longer,
     enable the debug pages, and try the `SafeBrowsingProtectionLevel` policy.
   - Whether to pass Debian's keys is an owner decision: the plan forbids API keys in files.
     Sourcing the keys inside the image would mean the wrapper's environment without the
     wrapper.
3. **Deprecated policies.** Chromium 156 marks `AutofillAddressEnabled` and
   `AutofillCreditCardEnabled` deprecated; both are still applied. chrome://policy lists an
   unset `AutofillSettings` that may be the successor. Not checked.
4. **D-Bus noise.** Each Chromium start logs about 35 D-Bus `ERROR` lines, because the
   container has no system or session bus. After start, nothing. It is harmless, but it
   floods the daemon's stderr at each start or restart.
5. **python3 in the image.** openbox depends on python3 (29 MB, used by its autostart
   script). Spec C §C2 says "No Python". Nothing runs it.
6. **TigerVNC version.** Trixie has 1.15.0; the research read 1.16.2 upstream. The flags M0
   needs are the same.
7. **User agent.** On arm64 the user agent still says `X11; Linux x86_64`, Chromium's frozen
   platform string.
8. **Free disk.** The podman machine had 18 GB free, not 4.5 GB as the plan says.

## Deviations from the M0 brief

- **Dev-only CDP passthrough.** `POST /v1/dev/cdp` (control scope, off unless
  `NODEUL_BROWSER_DEV_CDP=1`) carries the smoke checks: evaluate, cookies, targets, window.
  For the same reason `nb-cdp` has no hand-written types for those commands.
- **Extra error codes.** `invalid_argument`, `unauthorized` and `forbidden` were added to the
  design's 20.
- **Auto-attach.** `Target.setAutoAttach` and the resume of new targets went into M0, from
  design §5.1 and the plan's M0 checklist.
- **Shell flag.** `--disable-dev-shm-usage` is a daemon flag, because the wrapper that used to
  add it is skipped.
- **Image packages.** `dbus-x11` is in the image: without it apt picks `dbus-user-session`,
  which pulls in systemd. python3 comes with openbox.
- **Socket mode.** `agent.sock` is mode 0666 and `control.sock` 0600.
