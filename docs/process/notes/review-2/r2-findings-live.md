# R2 findings: the live view (nb-live and its wiring)

Reviewer: cold security read, 2026-12-04. Scope: `crates/nb-live/` (all), `crates/nb-daemon/src/http/{access,serve,mod,routes,control}.rs`, `crates/nb-daemon/src/{display,control,gate}.rs`, design §6 and §8, `docs/process/notes/m2/m2-{plan,live,control}.md`. Nothing was run against a container. One probe test was added to `crates/nb-live/tests/`, run with `CARGO_TARGET_DIR=target/r2-live`, and deleted; `cargo test -p nb-live` passes (29 + 7).

Counts: 0 critical, 6 major, 6 minor.

## Findings

1. **major. A page in the agent's Chromium can hide the real address bar while the agent asks the person to sign in.**
   - Where: `image/chromium-policy.json:1-18` (no `FullscreenAllowed`), `crates/nb-live/viewer/viewer.js:56-57`, `docs/design.md:638`.
   - Attacker: any web page the agent visits (b). Needs no token, only one user activation. The agent's CDP click gives one, and so does the person's first click after taking control.
   - Steps:
     1. The page calls `requestFullscreen()`. Chromium's tab fullscreen hides the tab strip and the omnibox.
     2. The page draws a fake toolbar showing `https://nid.naver.com/...` above a fake login form. `navigator.keyboard.lock()` can make Esc need a long press.
     3. Through prompt injection, the agent calls `request_help(sign_in, "네이버에 로그인해 주세요")`. The viewer shows that text in its own header as "Request: ...". The header is trusted chrome, and the agent controls the text.
     4. The person arrives minutes later, after Chromium's exit-fullscreen bubble is gone. They see what looks like Chromium on Naver, take control, and type their id, password and OTP.
   - Result: the person's real credentials go to the attacker. Design §6.2 relays the whole display so that "the person who types a password sees the real address bar". This breaks that premise.
   - Fix direction: set the policy `FullscreenAllowed: false`. Show the focused tab's origin, as the driver knows it, in `/v1/live/state` and in the viewer header next to the help request. That gives the person a source the page cannot draw.
   - Sureness: read only. Fullscreen through the relay was not run.

2. **major. Holding input reaches the daemon user's files and the whole browser, not just the page. A controller live token becomes the control token and a persistent implant.**
   - Where: `image/chromium-policy.json:1-18` (no `URLBlocklist`, `ExtensionInstallBlocklist` or `DeveloperToolsAvailability`), `crates/nb-driver/src/address.rs:123-128` (`refused` passes every non-http(s) commit), `dev/common.sh:135-140`, `crates/nb-daemon/src/http/access.rs:31-32`.
   - Attacker: whoever holds a controller live token: the person, anyone they forwarded the link to, or anyone who reads it from a log (finding 3).
   - Steps:
     1. Take control and press Ctrl+L.
     2. Open `file:///run/secrets/control-token`. The dev scripts mount it as uid 1000, mode 0400. A Kubernetes Secret volume defaults to 0644. Chromium runs as the daemon's uid either way, so it shows the token. The driver's post-commit check returns `None` for `file:`. With env tokens the same applies to `/proc/<daemon pid>/environ`; that variant was not tried.
     3. Use the token as Bearer on TCP 7310. That is the control scope: mint live tokens at will, approve the agent's guarded steps (`/v1/approvals`), read traces and screenshots, pause, cancel. `/v1/dev/cdp` too if it is on.
     4. Alternatively, install an extension from the Web Store through the real Chromium UI. Nothing blocks installs. It lives in the profile on `/data`, survives restarts and reads every later page, sign-ins and payments included.
     5. `file:///data/...` also shows the journal, the traces and the profile's files.
   - Result: access.rs intends a controller token for "take and hand back only". In practice it is the daemon user's file access plus the control scope. Combined with finding 3, a 10-minute token leak becomes permanent access.
   - Fix direction: add policies `URLBlocklist` for `file://*`, `chrome://*`, `devtools://*` and `view-source:*`, with `URLAllowlist` for any chrome:// page people need. Add `ExtensionInstallBlocklist: ["*"]` and `DeveloperToolsAvailability: 2`. Also make the token files unreadable by Chromium's uid, for example by running Chromium as a uid separate from the daemon.
   - Sureness: trace of the policy file, the driver's commit rule and the mounts. Not run in a container.

3. **major. The live token travels in the WebSocket's query string, which TLS-terminating proxies and API servers log.**
   - Where: `crates/nb-live/viewer/viewer.js:29`, `crates/nb-live/src/http.rs:68`, `:301-306`.
   - Attacker (d): anyone who can read the access logs of the ingress, proxy or API server in front of the daemon, or the log pipeline behind them. nginx's default `$request` and Traefik's `RequestPath` include the query.
   - Steps:
     1. The person opens `/live/#token=T`. The page connects to `wss://…/v1/live?token=T`, and the front proxy writes `T` to its log.
     2. Within the TTL (default 10 min, max 1 h), the log reader opens `/v1/live?token=T` and watches the signed-in browser.
     3. With a controller token, they also `POST /v1/control/take`, which is allowed straight from AGENT, and type into the person's Naver, shop and payment sessions. Finding 2 then turns that into the control token.
     4. A second channel: the link `…/live/#token=T` is an ordinary visited URL. Global and synced history and the messenger that delivered it keep it. `replaceState` only rewrites the current history entry. Whether browsers keep the original in global history was not verified. Per finding 5, an expired `T` still answers state, take and release while the person's own connection is open.
   - Result: session takeover by log readers within the TTL.
   - Fix direction: send the token in `Sec-WebSocket-Protocol`. noVNC's `wsProtocols` takes extra values; the server selects `binary` and reads the token from the offered list. Alternatively, swap the bearer token for a single-use ticket valid a few seconds (POST with Bearer) just before opening the socket.
   - Sureness: trace.

4. **major. Input goes to every connection of the token that took control, not to the one connection. There is no per-token connection cap.**
   - Where: `crates/nb-live/src/http.rs:240-243`, `crates/nb-daemon/src/control.rs:199-201`, `crates/nb-live/src/token.rs:148-154`, `docs/design.md:663` (says "only the one connection that holds control").
   - Attacker: anyone else who has the same controller link: forwarded, on a shared device, from history, or from logs (finding 3).
   - Steps:
     1. The person takes control and starts signing in or paying.
     2. The second party opens `/v1/live` with the same token. Nothing limits connections per token.
     3. They finish the 14-byte handshake. Their keys, pointer events and clipboard pass, because `may_send` compares token ids only.
     4. `opened` fires only for a token's first connection (`http.rs:186-189`). The person's page still says "You hold control" and shows no second party.
   - Result: covert input into the person's session, for example changing a recipient account between their keystrokes or pressing "pay".
   - Fix direction: allow one live connection per controller token, where a new one closes the old, or bind the holder to the connection that asked. Show the person how many connections use their link.
   - Sureness: trace.

5. **major. Neither expiry nor hand-back ends a token's access, and nothing can revoke it.**
   - Where: `crates/nb-live/src/token.rs:135-139`, `:179`, `:190-193`, `crates/nb-live/src/http.rs:199-223` (expiry is never re-checked), `crates/nb-daemon/src/http/control.rs:36-45` (no revoke or close route).
   - Attacker (f): a former controller or viewer who keeps one WebSocket open. noVNC stays connected by default.
   - Steps:
     1. The token expires. The connection goes on, and `check()` keeps accepting the token while any connection is open. So `/v1/live/state`, take and release keep working.
     2. The holder watches indefinitely, including the next person typing.
     3. Whenever the state is AGENT, HELP_REQUESTED or PAUSED, they take control again.
     4. `take` needs no open connection. So a fresh token, or an expired one with any connection open, can also put the browser in HUMAN with nobody able to type. That blocks the agent for the 10-minute idle limit, and it can be repeated.
   - Result: unbounded access from a token meant to last minutes. The control plane has no remedy short of restarting the daemon. Design.md:672 states the "open connections last" interpretation; it should be revisited.
   - Fix direction: close a token's connections at expiry (or after a hard maximum lifetime), and stop accepting expired tokens for take. Add a control-scope route that forgets a token and closes its connections.
   - Sureness: proved by the probe test. Two seconds after a 1 s viewer token expired, its connections still relayed an update to the display and `/v1/live/state` answered 200. Also `token.rs:303-328`.

6. **major. Any token holder, a viewer included and even after expiry, can hold all 8 live slots and lock out the controller.**
   - Where: `crates/nb-live/src/http.rs:79-88`, `crates/nb-live/src/lib.rs:48-55`.
   - Attacker (e): the holder of any live token.
   - Steps:
     1. Open 8 WebSockets. There is no cap per token or per role.
     2. Send the handshake on each, one 14-byte message.
     3. Idle. Every further `/v1/live`, the controller's included, gets 503. Per finding 5, the slots stay taken after the token expires.
   - Result: the human takeover path stays closed until the daemon restarts. A `request_help` for sign-in or payment ends `nobody_came`.
   - Fix direction: cap connections per token (for example 2) and reserve at least one slot for controller tokens. Pair this with expiry and revocation from finding 5.
   - Sureness: proved by the probe test. A 1 s viewer token held 8 connections, and 2 s after it expired a fresh controller token got 503.

7. **minor. Text the holder pastes stays on the X clipboard and the PRIMARY selection after hand-back.**
   - Where: `crates/nb-daemon/src/display.rs:111-115` (no `-SetPrimary=0`), `crates/nb-live/src/filter.rs:204-209`, `:314-325`.
   - Attacker: the agent, or a page that steers it (b, c), after the person hands back.
   - Steps:
     1. The holder pastes a password or card number with `ClientCutText`. Any client with a paste feature does this; the built-in page has none today, a web viewer would.
     2. Xvnc keeps that connection's text as CLIPBOARD and, with `SetPrimary` on by default, as PRIMARY. It serves the text to any X client while that connection stays open (m2-live notes).
     3. After hand-back, the agent's `act press Control+V` or a middle click puts the text into a field. A page that got the agent to do this reads its `paste` event. Text the person copied inside the browser during HUMAN stays the same way.
   - Result: a human-entered secret reaches the model or the page, against design.md:620.
   - Fix direction: when a connection that pasted stops holding input, send an empty `ClientCutText` for it. Add `-SetPrimary=0`.
   - Sureness: read only. The Xvnc behaviour is from the m2-live notes; the agent-side paste was not tried.

8. **minor. A viewer can make Xvnc encode full frames at maximum compression as fast as it reads them.**
   - Where: `crates/nb-live/src/filter.rs:202` (`FramebufferUpdateRequest` passes for every role), `:60-62` (compress levels up to 9 allowed).
   - Attacker (e): any token holder.
   - Steps: on each of the 8 connections, send `SetEncodings [ZRLE, -247]` once, then a stream of non-incremental full-screen update requests. Read and discard everything Xvnc sends.
   - Result: Xvnc is also the X server, and its single thread spends its time in zlib-9. Chromium's presents and the agent's steps slow down for everyone, up to Xvnc's frame rate times 8.
   - Fix direction: let a non-incremental request pass at most once a second per connection, rewriting the rest to incremental. Drop compress levels above about 6.
   - Sureness: read only. Not measured (no load tests).

9. **minor. Input approved just before a release or idle expiry reaches the display after it. On take, the agent's running step keeps acting.**
   - Where: `crates/nb-live/src/relay.rs:193-203`, `crates/nb-daemon/src/control.rs:251-275`.
   - Attacker: a holder, careless or deliberate.
   - Steps:
     1. The gate is asked per message when the message is parsed. Up to one WebSocket message (128 KiB, about 16k key events) can be approved in one go.
     2. That input is written to `vnc.sock`, or waits up to 10 s if Xvnc is slow, and Xvnc injects it after the state is already AGENT.
     3. In the other direction, after a take the agent's current step finishes (m2-control measured 0.8 s), so CDP input and the person's X input overlap.
   - Result: a tail of human input lands while the agent acts, and the reverse. The §6.6 arbitration is not exact at the edges.
   - Fix direction: make the agent's first call after leaving HUMAN wait a short settle (about 200 ms). Keep the gate shut after a take until the agent's running step has ended.
   - Sureness: trace.

10. **minor. Tokens, the screen and every keystroke travel in clear text behind the proxy.**
    - Where: `crates/nb-daemon/src/config.rs:42` (plain HTTP on `0.0.0.0:7310`), `crates/nb-live/viewer/viewer.js:28` (`ws:` on an http page).
    - Attacker (d): anyone who can read packets on the hop from the proxy to the pod. Cross-node pod traffic on K3s flannel VXLAN is unencrypted by default; so is a 7310 published beyond the proxy.
    - Result: the control and agent bearer tokens, live tokens, the full screen and typed passwords.
    - Fix direction: this follows from the "no TLS" rule. Keep the hop on the node or on an encrypted CNI (WireGuard backend), never publish 7310 past the proxy, and say so in design §10.
    - Sureness: trace. By design.

11. **minor. No test checks the vendored noVNC files against their recorded hashes.**
    - Where: `crates/nb-live/src/viewer.rs:136-148` (compares file names only), `crates/nb-live/vendor/novnc.sha256`.
    - Attacker: a careless edit, or a change hidden in a large diff, under `vendor/novnc/`.
    - Result: the edited file is embedded and served to people's browsers, the same origin that holds the live token. Today all 61 files match: `shasum -a 256 -c` gave no mismatch, and no code or script reads `novnc.sha256`.
    - Fix direction: add a unit test that hashes every `NOVNC` asset against `novnc.sha256`, with `sha2` as a dev-dependency.
    - Sureness: proved by grep and shasum.

12. **minor (cost). Every viewer load fetches about 613 KB of scripts again in full.**
    - Where: `crates/nb-live/src/http.rs:143-158`.
    - Path: `Cache-Control: no-cache` with no `ETag` or `Last-Modified` means the browser cannot revalidate and fetches again. There is no compression. The scripts are noVNC (607,276 bytes) plus the page's own (5,743). The cost lands on every open and on every reload after a link expires, on a phone too.
    - Fix direction: serve noVNC under a versioned path with `Cache-Control: public, max-age=31536000, immutable`, or give each embedded file an ETag of its hash.
    - Sureness: trace. Sizes are from m2-live's measurements.

## Checked and found sound

- **Token generation and comparison.**
  - Tokens are 32 bytes from `getrandom`.
  - An RNG failure gives a 500 with no weak fallback.
  - Every held token is compared in constant time. Hex decoding reveals only the format of the presented string.
  - Ids are not secrets.
- **No token leaks in logs, bodies or the page.**
  - The daemon and nb-live log token ids and roles only.
  - Error bodies and WebSocket close reasons never echo a token or a query.
  - `tracing-subscriber` is built without `tracing-log` and axum without `tracing`, so tungstenite's frame logging cannot reach the log.
  - noVNC logs at `warn` by default, so its "connecting to <url>" line is not printed.
  - The page keeps the token in a module variable, not in the DOM or storage.
- **Authorization across roles and listeners.**
  - A viewer token gets 403 on take and release.
  - A live token is 401 everywhere else on TCP and is ignored on `agent.sock`.
  - The live routes are not served on `agent.sock`, where they get 403.
  - Expired tokens without a connection are forgotten.
  - `/v1/live/state` takes the Bearer header only.
- **The input filter.**
  - Each of the six message types has an exact length.
  - Unknown types are refused from their first byte, and negative or oversized `ClientCutText` from its header, so the parser cannot desynchronise.
  - Splitting and packing are covered by tests.
  - No byte passes before `ClientInit`, and the shared flag is forced.
  - `SetEncodings` is cut to the allow-list, so Xvnc never offers Fence, ContinuousUpdates, ExtendedDesktopSize, the QEMU key events, xvp, DesktopName or the extended clipboard, and never needs a reply the filter would refuse.
  - The role is checked before the gate, so a viewer's input never reaches it.
  - Type 251 is refused, backed by `-AcceptSetDesktopSize=0`.
  - Held keys and buttons are released on the former holder's next dropped message or at close. noVNC sends motion constantly and key-ups on blur, so this happens at once in practice.
- **Clipboard out.** `-SendCutText=0 -SendPrimary=0 -AllowOverride=` mean no `ServerCutText` reaches any viewer, so server-to-viewer bytes need no parser.
- **The viewer page.**
  - Every string from the server or the agent (label, holder, help, error message) is set with `textContent`, so nothing can inject script.
  - The CSP is tight, with `frame-ancestors 'none'` plus `X-Frame-Options: DENY`, so the take button cannot be framed.
  - The page and the state are `no-store`, with `no-referrer` and `nosniff`.
  - State reads and control calls need a header, so they cannot be made cross-site (no CSRF).
- **No Origin check on `/v1/live`.** The probe showed a cross-site `Origin` is accepted. That is not exploitable while the only credential is a token in the URL. It would become cross-site WebSocket hijacking if a front proxy ever authenticates by cookie and injects the token.
- **DNS rebinding** against a local dev daemon reaches only static files and the health checks.
- **Resource bounds.**
  - Buffers per connection are bounded: a 64 KiB read chunk, a 256 KiB WebSocket write cap, a 128 KiB incoming message cap, and `pending` holding at most one message.
  - Handshake and stall limits are 10 s, and TCP keepalive still applies after the upgrade.
  - A failed attempt costs a hex decode and a scan of at most 256 tokens. It opens no display connection and writes no log line.
  - Opening the display is serialized and bounded at 2 s, with `-UseBlacklist=0`.
- **Shutdown.** `Display::stop` ends Xvnc, so relays close with 1001 within about 1 s, and dropping the runtime ends the rest. Live connections cannot outlive the stop budget, although `Servers::stop` does not drain them.
- **The hot path.**
  - Display to viewer: the read `Bytes` goes into tungstenite without a copy, apart from its own out-buffer copy. `reserve` reclaims the 64 KiB buffer, there is one timer per chunk, and no lock is taken.
  - Viewer to display: one copy into `pending`.
  - The gate is one atomic load per input message, plus one clock read in `input_seen`. The single-threaded runtime means state and holder changes cannot interleave with a message's gate check.
  - Nothing here needs changing.
- **Control-scope `take` naming a viewer's id** makes that page show "You hold control", but the role check still drops its input.

## Not covered

- Nothing was run in a container, against real Xvnc or Chromium. Findings 1, 2, 7 and 8 are read only.
- What Chromium and Firefox keep in global and synced history after `replaceState`.
- Fuzzing the filter.
- TigerVNC 1.15's server-side handling of odd `SetPixelFormat` values, beyond what the filter checks.
- noVNC 1.7.0's code beyond logging and the clipboard.
- `examples/probe.rs`.
- The front proxy that agent-navigator or budeul-devops will put in front: its log format and whether it adds cookies.
- `serve.rs` beyond how upgrades leave it.
