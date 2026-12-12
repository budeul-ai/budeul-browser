# M2 live side (nb-live): notes

Builder: live (H). State of this file: DONE (2026-12-04). Built and verified against a real
container (see "Verification"); gates at the end of "Verification". The first section is what the other sides
need, kept as built.

## For the other sides

### Interface as built (changed from m2-plan.md)

```rust
// nb_api::control::LiveTokenId is the handle (in nb-api, so D's StateResponse can name it).
pub struct LiveTokens { .. }                          // memory only, at most 256 tokens
impl LiveTokens {
    pub fn new() -> Self;
    /// ttl cut to MAX_TTL (1 h), no floor (1 s works); label trimmed, cut to 80 chars,
    /// control chars -> space. Ids from 1, never reused. Fails only if the kernel's random
    /// source fails.
    pub fn issue(&self, role: LiveRole, label: &str, ttl: Duration) -> Result<Issued, RandomError>;
    /// Constant time over every entry. Some(info) while the token is unexpired OR has a
    /// live connection open (so take/release/state keep working for a person who is
    /// watching when the token runs out). A new WebSocket needs an unexpired token.
    pub fn check(&self, token: &str) -> Option<TokenInfo>;
}
pub const DEFAULT_TTL: Duration = 10 min;  pub const MAX_TTL: Duration = 1 h;
pub struct Issued { pub secret: LiveSecret, pub info: TokenInfo }   // LiveSecret::expose() -> &str; Debug redacts
pub struct TokenInfo { pub id: LiveTokenId, pub role: LiveRole, pub label: String, pub expires_at_ms: u64 }
pub trait InputGate: Send + Sync + 'static {
    fn may_send(&self, token: LiveTokenId) -> bool;   // asked per input message, controller tokens only
    fn input_seen(&self, token: LiveTokenId);         // per input message that went through
    fn view(&self, token: LiveTokenId) -> LiveView;   // per GET /v1/live/state (page polls 1/s)
    fn opened(&self, token: &TokenInfo);              // the token's FIRST open connection
    fn closed(&self, token: LiveTokenId);             // the token's LAST connection closed
}
pub struct LiveView { pub control: ControlState, pub holder: Option<String>,
                      pub holds_input: bool, pub help: Option<HelpRequest> }
pub struct LiveStateResponse { pub label, pub role, #[serde(flatten)] pub view: LiveView }
pub struct LiveLimits { pub connections: usize /* 8 */, pub stall: Duration /* 10 s */,
                        pub handshake: Duration /* 10 s */ }   // Default impl
pub struct Live { .. }
impl Live {
    pub fn new(tokens: Arc<LiveTokens>, gate: Arc<dyn InputGate>, display: PathBuf /* vnc.sock */,
               limits: LiveLimits) -> Self;
    pub fn tokens(&self) -> &Arc<LiveTokens>;
}
pub fn router<S: Clone + Send + Sync + 'static>(live: Arc<Live>) -> Router<S>;  // state-generic, merges anywhere
pub use filter::{MAX_CUT_TEXT /* 65536 */, MAX_ENCODINGS /* 64 */, Refusal};
```

Changes from the plan: `issue` takes `&str` and returns `Result`; `TokenInfo` has
`expires_at_ms`; `check` also accepts an expired token that has a connection open (above);
`LiveView` has `holds_input` and `help`; `LiveStateResponse` added; `LiveLimits` added;
`router` is generic over the state; `opened`/`closed` are per token, not per connection.

### Routes (all in `router`, all check live tokens themselves)

| route | auth | answer |
|---|---|---|
| `GET /v1/live` | `?token=<64 hex>` (first `token=` in the query) or `Authorization: Bearer` | 101 WebSocket carrying RFB in binary messages. Subprotocol `binary` is selected if the client offers it; not required. Refusals below. |
| `GET /v1/live/state` | Bearer only (query not read) | `LiveStateResponse` JSON, `Cache-Control: no-store`; 401 otherwise |
| `GET /live` | none | 308 to `live/` |
| `GET /live/` | none (page reads `#token=` from the fragment, then strips it with `history.replaceState`) | the page; CSP `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`, `X-Frame-Options: DENY`, `Cache-Control: no-store` |
| `GET /live/{file}` | none | `viewer.js`, `viewer.css`, `novnc/...` (noVNC 1.7.0, unmodified); `Cache-Control: no-cache`; 404 JSON otherwise |

Every served file: correct `Content-Type`, `X-Content-Type-Options: nosniff`,
`Referrer-Policy: no-referrer`. The page's buttons call `POST ../v1/control/take` and
`/release` with the live token as Bearer and body `{"by": "<label>"}` (or `{}` before the
first state arrived); a 4xx body's `error.message` is shown to the person.

### What the control side (D) must do to wire it

- Hold one `Arc<LiveTokens>` (issue on `POST /v1/live-tokens`, `check` on take/release with a
  live token) and one `Arc<Live>`; implement `InputGate` on the control state (done in
  `crates/nb-daemon/src/gate.rs`). `may_send` must be an atomic read: it is asked per message.
- Merge `nb_live::router(live)` on the TCP listener and the control socket, OUTSIDE
  `access::authorize` and `serve::limit_body` (merge after `.layer(...)`, as in the size
  measurement below). Never on the agent socket.
- hyper: `serve_connection(...).with_upgrades()`; without it the 101 is sent and the upgrade
  never completes. After the upgrade the WebSocket runs in its own task: it is not under
  serve's 64-connection cap, idle eviction or graceful shutdown; nb-live's own cap (8) applies,
  and relays end with 1001 when Xvnc exits.
- `TCP_NODELAY` on accepted TCP sockets (`stream.set_nodelay(true)`). Measured without it: the
  first full update over the relay took 42-45 ms instead of 2-3 ms (Nagle + delayed ACK). The
  example server does it (`examples/serve.rs`).
- Do not log request URIs or queries for `/v1/live` (the token is in the query). nb-live logs
  only token ids and roles.
- A method that is not GET on these paths: 405 from axum; set your fallback if you want the
  daemon's JSON error body there.

### For the harness (answers to m2-harness.md "H (live)")

1. Viewer: `/live/#token=<token>` (`/live` redirects 308). WebSocket: `/v1/live?token=<token>`
   or Bearer; offering subprotocol `binary` is optional (noVNC offers it; it is then selected).
   RFB as the e2e client plans: the server side sends `RFB 003.008\n`; the client sends the
   same; then gets `[1, 1]` (one type, None), sends `[1]`, gets `[0,0,0,0]`, sends ClientInit
   (any shared value; forced to 1), gets Xvnc's ServerInit (1280x800, name `budeul-browser`).
   The relay answers the handshake itself (Xvnc's half was done before the 101; see
   Decisions), so the bytes are as Xvnc's, without a server round trip. Messages may be split
   over or packed into WebSocket messages freely.
2. Statuses and closes:
   - unknown token, expired token, no token: HTTP 401 `unauthorized`, `WWW-Authenticate:
     Bearer`, body "this call needs a live token that is known and has not expired". An
     expired token keeps a connection that was opened before expiry until it closes; `GET
     /v1/live/state` with it answers 200 while such a connection is open, 401 after.
   - plain GET (no upgrade) with a good token: 400 `invalid_argument`.
   - 9th connection (cap 8): 503 `internal`, "8 live connections are open, the most this
     browser serves; close one and retry". Display missing or refusing: 503 `internal`, "the
     display is not available" (reason in the daemon log).
   - message type outside 0,2,3,4,5,6 (incl. 1, 7, 8, 150, 248-255): close 1008, reason
     "message type N is not allowed". SetDesktopSize 251: the same (1008, "message type 251
     is not allowed"); the screen stays 1280x800.
   - ClientCutText with negative length: 1008 "ClientCutText has a negative length; the
     extended clipboard is not offered". Over 65536: 1008 "ClientCutText of N bytes is longer
     than 65536 bytes" (refused as soon as its 8-byte header arrives). 65536 exactly passes.
   - SetEncodings count > 64: 1008. Bad SetPixelFormat: 1008. Version other than 3.8 or
     security type other than 1: 1008.
   - a text WebSocket message: 1003. A WebSocket message over 128 KiB: the WebSocket errors
     (1002 if the close frame still goes out). No ClientInit within 10 s: 1008 "the viewer did
     not finish the RFB handshake in 10 s". A viewer that takes nothing for 10 s: dropped (1008
     "the viewer took nothing for 10 s", usually unseen: the TCP connection is reset). Display
     closed: 1001. Viewer closed: 1000.
   - key/pointer/clipboard from a `viewer` token, or from a `controller` token that does not
     hold input: dropped silently, connection stays open.
   - SetEncodings is rewritten: only Raw, CopyRect, Hextile, Tight, ZRLE, LastRect, Cursor,
     DesktopSize and the quality/compress levels reach Xvnc. Asking for ExtendedDesktopSize
     (-308) gets plain updates with no -308 rectangles.
3. `ttl_s`: nb-live has no floor; D accepts 1..=3600 (`crates/nb-daemon/src/http/control.rs`),
   default 600 s (`DEFAULT_TTL`). 1 s and 2 s work.
4. `vnc.sock` stays `-rfbunixmode 0600` (unchanged). `-SendCutText=0 -AcceptCutText=1` are in
   Xvnc's arguments (`crates/nb-daemon/src/display.rs`), verified on TigerVNC 1.15.0.
   For the clipboard case: Xvnc drops a client's clipboard when that connection closes, so
   keep the connection that sent ClientCutText open until the paste happened (Ctrl+V, then
   about a second; `examples/probe.rs` `paste` does this). No ServerCutText ever arrives with
   these flags; with the stock flags it does (baseline below).
- Set `TCP_NODELAY` on the test client too, or the first updates take ~40 ms more.
- `examples/probe.rs` is a working reference client (handshake, screen, input, paste, copy,
  send TYPE, text, idle, stall, limit, control).

### For the reviewer (R2)

- Server-to-viewer bytes are not parsed. Clipboard confidentiality rests on Xvnc's
  `-SendCutText=0`. Xvnc's `AllowOverride` default lets `vncconfig -set SendCutText=1` change
  it at runtime from an X client on the display; X access is limited to the daemon's user and
  the xauthority file. `-noclipboard` would also stop pasting in. Not changed (my brief allows
  only the two flags).
- Xvnc also accepts SetDesktopSize by default (`AcceptSetDesktopSize`); the filter refuses type
  251, and nothing else talks RFB to vnc.sock. `-AcceptSetDesktopSize=0` would be a second
  wall; D's file.
- Xvnc's blacklist (`UseBlacklist`, threshold 5, 10 s doubling) counts unauthenticated
  connections per peer address; every connection on vnc.sock has the same address. Handled in
  the relay (Decisions 1); `-UseBlacklist=0` would remove the hazard outright. D's file.
- The token travels in the WebSocket query (browsers cannot set headers). Chromium's history
  keeps the viewer URL with `#token=` until the page's `replaceState` runs.
- `examples/serve.rs --dev-links` hands tokens to anyone who reaches its port (test tool only).

## Decisions

1. The relay authenticates at Xvnc itself, before the 101, one connection at a time (a
   `tokio::sync::Mutex` in `Live`, 2 s for wait + connect + handshake), and answers the
   viewer's handshake itself. Found in the real container: TigerVNC 1.15 marks every
   connection that has not authenticated against the peer address (`Blacklist::isBlackmarked`
   adds a mark on each attempt, `queryConnection` clears it on success); on vnc.sock all
   peers share one address, so 5 connections still in the handshake (or 5 that left before
   it) got the socket blacklisted for every viewer: "RFB 003.003" + "Too many security
   failures" for 10 s, doubling. Reproduced with 9 connections that did not handshake. With
   the change the same burst gives 8 open + 503 and no blacklisting; a viewer can no longer
   leave a connection unauthenticated at Xvnc. Side effects: Xvnc never sees a viewer byte
   before ClientInit; a display that is down or refusing is a 503 before the upgrade.
2. A viewer must send ClientInit within 10 s (`LiveLimits::handshake`), else 1008: a token
   holder cannot park slots with half-open connections.
3. Viewer-to-display input that the gate refuses is dropped silently; keys and buttons that
   went down while input passed are released when the gate closes or the connection ends.
4. Stall: a viewer that has not taken a chunk (64 KiB) within 10 s is dropped. Memory per
   connection: one 64 KiB read buffer, WebSocket write buffer capped at 256 KiB, incoming
   message cap 128 KiB.
5. 401 for every token problem (unknown, expired, wrong place); the body does not say which.
6. Token in the query for the WebSocket only; the state route takes Bearer only.
7. noVNC 1.7.0 vendored unmodified (core/ + vendor/pako + licences), embedded with
   `include_bytes!` in a hand-written table (`src/viewer.rs`), no build script. Not
   compressed: precompressed copies would change the vendored set or need a build step.
8. Example binary flips the gate with `POST /v1/control/take|release` (controller Bearer),
   mirroring D's routes, so the viewer page's buttons work against it.

`deny.toml`: nothing needed; `cargo deny check` passes with axum `ws` (tungstenite 0.29,
sha1, base64, rand 0.9, getrandom 0.3).

## Measurements

- Release binary size added (aarch64-unknown-linux-musl, profile release: lto fat, cgu 1,
  strip): the M1 checkpoint daemon 3,107,248 bytes; the same tree with nb-live merged into
  `app()` (a no-input gate, one token issued) 3,949,448 bytes: +842,200 bytes. Of that,
  embedded files 613,019 bytes (noVNC 607,276; page, script, style 5,743), code about
  229 KB. n=1 build each; scratch tree, not the checkout.
- Full-screen Raw update (1280x800x32bpp, 4 MB) inside the container, client in the same
  container: through the relay (WebSocket over loopback TCP, both sides TCP_NODELAY) 1-3 ms,
  n=18 (3 runs x 6); straight to vnc.sock 1-2 ms, n=12. Without TCP_NODELAY on either side
  (2 runs x 6) updates 1-2 or 1-3 of each connection took 42-45 ms; with it on the server
  only (3 runs x 6) update 1 took 42-43 ms. Handshake through the relay 0-1 ms.
  Single connection, no load (no load tests on this machine).
- Stall: with a 4 KiB receive buffer and nothing read, the connection was dropped 11 s after
  opening (limit 10 s); ~1.7 MB had been taken by kernel buffers (n=2).

## Verification

Unit and integration tests (`cargo test -p nb-live`): 29 unit (filter 13: every message
type and length, split at every byte, packed, refusals, SetEncodings rewrite, shared flag,
gate on/off, held keys released, caps incl. 65536 passing and 65537 refused; relay 8:
pass-through, handshake answers, refusal writes nothing, text, stall, handshake limit,
display closing, Xvnc-side handshake incl. the blacklist answer, one-at-a-time with a slow
fake Xvnc, timeout; tokens 4 incl. a 1 s ttl; viewer table 3; token from header or query 1)
+ 7 integration (`tests/router.rs`, real axum server, tokio-tungstenite client, fake Xvnc).

Real thing, container `budeul-browser-live` from `localhost/budeul-browser:dev`, daemon from
the M1 checkpoint with only the two Xvnc flags added, example server as uid 1000 on 7316,
probe as uid 1000, agent tools as 65534:

- Handshake + full 1280x800 update through the relay; name "budeul-browser".
- Input, field page `/dev/field` opened with `act goto`, value read with `extract form`:
  viewer typing with gate off and on: nothing; controller with gate off: nothing; controller
  after take: `controllertwo` arrived; after release: nothing. Viewer token's take: 403
  (example's rule). Gate's counter counted only the controller's passed messages.
- Clipboard in: controller holding input pasted `relaypaste` (ClientCutText, Ctrl+A, Ctrl+V)
  and the field showed it; viewer and gate-off pastes changed nothing and were not counted.
- Clipboard out: Ctrl+A, Ctrl+C on the field: no ServerCutText in 3 s through the relay or
  straight to vnc.sock. Baseline container `budeul-browser-live-base` with the stock daemon:
  ServerCutText (6 bytes) through the relay and straight. Xvnc command line shows both flags.
- Types 1, 7, 8, 150, 248, 250, 251, 252, 255 from controller and viewer: 1008 with the
  reason; screen still 1280x800 after 251. Straight to Xvnc, 251 with zero bytes made Xvnc
  drop the connection (a valid SetDesktopSize straight to Xvnc was not tried: it would resize
  the shared display).
- Text message: 1003. Idle (no handshake): greeting, then 1008 after 10,006 ms.
- Stall 15 s: dropped at 11 s, log reason "the viewer took nothing for 10 s"; stall 5 s:
  still open.
- Cap: 9 at once -> 8 open, 9th 503 (twice, viewer and controller tokens); then a screen and
  the shared check at once: no "Blacklisted" lines in Xvnc's log.
- Shared: two connections both asking shared=0 through the relay: the first still gets
  updates. Straight to Xvnc the first is dropped (positive control).
- Viewer page in the container's Chromium (`act goto http://127.0.0.1:7316/dev/viewer?role=..`
  -> `/live/#token=..`): viewer: "Connected", "The agent drives; your input is not sent.", no
  buttons, URL shown without the fragment. Controller: "Take control" -> "You hold control:
  your keys and clicks go to the browser.", canvas focused, gate holder set; "Hand back" ->
  agent again; leaving the page closed the token's connection (open_tokens 0). CSP
  `connect-src 'self'` allowed the same-origin ws:.
- Server log: no 64-hex string, no query or URI (checked with grep).
- After Decision 1 changed the handshake, repeated on the final build: gate off/on for viewer
  and controller (only the controller's `dd` with gate on arrived), viewer paste (nothing),
  controller paste (`newpaste`), copy (no ServerCutText), types 150 and 251 (1008), text
  (1003), stall 15 s (dropped), cap, shared, idle, the page; no "Blacklisted" in Xvnc's log.

Not verified: the page's own input path (keys typed into the live page inside the same
display would loop back into it); the page in a browser outside the container; TLS (wss) via
a proxy; the daemon serving the router (D's wiring); x86_64.

Gates, run last on the final tree: `cargo fmt --all --check` (no diff in nb-live or
display.rs; others' files had diffs), `taplo fmt --check` ok, `cargo clippy -p nb-live
--all-targets --all-features -- -D warnings` ok, `cargo test -p nb-live` 29 + 7 pass,
`cargo deny check` ok. Containers `budeul-browser-live` and `-base`, their volumes and
secrets removed; no token file left in the scratch directory.

## Files

- `crates/nb-live/src/{lib,filter,relay,http,token,gate,viewer}.rs`, `tests/router.rs`
- `crates/nb-live/viewer/{index.html,viewer.css,viewer.js}`
- `crates/nb-live/vendor/novnc/` (61 files), `vendor/novnc.sha256`, `vendor/README.md`
- `crates/nb-live/examples/serve.rs`, `examples/probe.rs`
- `crates/nb-daemon/src/display.rs`: two Xvnc arguments
- root `Cargo.toml` `[workspace.dependencies]`: getrandom, futures-util, tokio-tungstenite
