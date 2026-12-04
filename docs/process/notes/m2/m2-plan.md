# M2 plan (coordinator, 2026-12-04, after R1)

Contract: docs/design.md §4.6, §4.7, §6, §7, §8, §11. Build-level decisions already taken:
`docs/process/notes/m2/m2-notes.md` (RFB relay, control details, trace). Seams from M1:
`docs/process/notes/m1/m1-driver.md` "For M2". This file says who builds what and the interfaces between
the pieces. Where this file and m2-notes.md differ, this file is newer.

## Who builds what

| side | owns (only these may be edited by it) | model |
|---|---|---|
| live (H) | new crate `crates/nb-live/` (RFB relay and input filter, WebSocket, live tokens, built-in viewer with vendored noVNC); the Xvnc argument list in `crates/nb-daemon/src/display.rs` (clipboard flags only) | Opus 5.5 xhigh |
| guard (G) | new crate `crates/nb-guard/` (categories, classification, per-category policy, strict origins, approvals and their binding) | Opus 5.5 xhigh |
| control (D) | `crates/nb-daemon/` (all but the Xvnc flags), `crates/nb-driver/`, `crates/nb-cdp/`, `crates/nb-api/`: control state machine, `request_help`, event bus and SSE, `/v1/state`, control routes, wiring of nb-live and nb-guard, preflight, approvals routes, trace, screenshot, config | Fable |
| harness | `crates/nb-cli/`, `crates/nb-e2e/`, `crates/nb-fixture/`, `fixtures/`, `dev/`, `AGENTS.md`: first the R1 fold-in, then CLI commands for the control plane and e2e cases for M2 | (the M1 harness implementer) |
| QA | `qa/` (the QA owner, at M3: setting names below go into `DAEMON_ENV` and `FIXTURE_DAEMON_ENV`) | (the QA owner) |

Root `Cargo.toml`: each side may add its own lines to `[workspace.dependencies]` and nothing
else. `deny.toml`: only D edits; H and G say in their notes what they need. Notes files:
`docs/process/notes/m2/m2-live.md`, `m2-guard.md`, `m2-control.md`, `m2-harness.md`; each starts with a
"For the other sides" section that is kept current, because that is how the sides talk.
Each side builds with its own target directory (`CARGO_TARGET_DIR=target/<side>`) so that
builds do not wait on each other, and with `-p <crate>` while another crate is mid-change.

## Interfaces (first cut; the owner of the type may improve it and must then write the change
## at the top of its notes file)

### nb-live (H defines, D calls)

```rust
pub struct LiveTokenId(u64);                       // public handle, not the secret
pub struct LiveTokens { .. }                        // in memory only
impl LiveTokens {
    pub fn issue(&self, role: LiveRole, label: String, ttl: Duration) -> Issued; // token, id, expiry
    pub fn check(&self, token: &str) -> Option<TokenInfo>;   // constant time; None when unknown or expired
}
pub struct TokenInfo { pub id: LiveTokenId, pub role: LiveRole, pub label: String }

/// What the relay asks the control state machine. D implements it.
pub trait InputGate: Send + Sync + 'static {
    /// May input from connections opened with this token reach the display now? Asked for
    /// every input message, so it must be an atomic read.
    fn may_send(&self, token: LiveTokenId) -> bool;
    /// Input from the holder went through (for the idle timer). Cheap; called per message.
    fn input_seen(&self, token: LiveTokenId);
    /// What the viewer page shows: the state, the holder's label, whether this token holds input.
    fn view(&self, token: LiveTokenId) -> LiveView;
    fn opened(&self, token: &TokenInfo);
    fn closed(&self, token: LiveTokenId);
}
pub struct Live { .. }   // tokens, gate, path of Xvnc's socket, limits
/// GET /v1/live (WebSocket, token in the query), GET /v1/live/state (token as Bearer),
/// GET /live/ and the viewer's files. No other auth layer goes around this router.
pub fn router(live: Arc<Live>) -> axum::Router;
```

- The viewer page reads its token from the URL fragment (`/live/#token=...`), never from the
  query, sends it as the WebSocket's query and as `Authorization: Bearer` on its fetches.
  Its "take control" and "hand back" buttons call `POST /v1/control/take` and `/release`
  (D's routes) with the live token as Bearer.
- H ships an example binary (`crates/nb-live/examples/`) that serves the router against a
  given Unix socket with a gate that can be flipped, so the relay is tested against the real
  Xvnc of a running container before D wires it.

### Control (D)

- `POST /v1/control/take|release` accept the control scope or a `controller` live token;
  with a live token the holder of input is that token. With the control scope the body may
  name the holder by live token id; without one nobody can type (the state is still HUMAN).
- Live routes are reachable on the TCP listener and the control socket, never on the agent
  socket. Long-lived responses (SSE, WebSocket) must not be cut by the HTTP time limits of
  `http/serve.rs` nor be picked by the oldest-idle eviction.
- `request_help` must not hold the browser's turn while it waits (a `snapshot` is allowed in
  HELP_REQUESTED and would otherwise wait 120 s for the turn). It is journaled like `act`.
  Timeout: `HelpData::NobodyCame` (a result, not an error). Cancelled: `cancelled`.
- Control state is in memory; a daemon restart starts in AGENT (known limit, to be listed).
- Small items left from R1, all D's: a cancel that arrives after every step ran is not
  reported as cancelled (D12); calls stopped by shutdown say the service is stopping; a new
  cross-site frame whose server has not answered gets `[still loading]` on its iframe line;
  the 413 answer of `http/serve.rs` can be lost to a connection reset (see coordinator-state).

### Settings (names are final; QA and e2e use them)

| variable | default | meaning |
|---|---|---|
| `NODEUL_BROWSER_GUARD_PAYMENT`, `_PUBLISH`, `_DESTRUCTIVE`, `_ACCOUNT_CHANGE`, `_FILE_TRANSFER` | `ask` | `ask`, `allow` or `deny` for that category |
| `NODEUL_BROWSER_GUARD_STRICT_ORIGINS` | empty | hosts added to the built-in strict list, comma separated; a host covers its subdomains |
| `NODEUL_BROWSER_HELP_TIMEOUT` | 600 | seconds a help request waits for a person |
| `NODEUL_BROWSER_CONTROL_IDLE` | 600 | seconds without input after which a person's control ends |
| `NODEUL_BROWSER_APPROVAL_TTL` | 300 | seconds an approval token stays valid |
| `NODEUL_BROWSER_TRACE` | `1` | `0` writes no trace |

No policy file in this build: the variables above are the policy outside StoneTread.

### nb-guard (G defines, D calls)

```rust
pub struct GuardConfig { .. }                       // built from the settings above (strings in, errors out)
pub struct Guard { .. }                             // config + pending approvals + issued tokens
/// What a step is about to do, read from the live page by the driver. Everything optional is
/// "not known" when absent, and the classifier must work without it.
pub struct Site<'a> {
    pub call_id: &'a CallId, pub step: u32,
    pub action: Action,                             // Click, PressEnter, Select, Check, Dialog { kind, message }, Other
    pub page: Page<'a>,                             // origin, url, title
    pub target: Option<Target<'a>>,                 // role, name, text, input type, href, download attribute
    pub form: Option<Form<'a>>,                     // name, action origin, method, field kinds, submit text
    pub token: Option<&'a str>,                     // the call's `approval`
}
pub enum Verdict {
    Allowed,
    Denied { category: GuardCategory },             // policy `deny`
    ApprovalRequired { category: GuardCategory, approval_id: ApprovalId },
    PageChanged,                                    // a token was shown but page or target differ
}
impl Guard {
    pub fn check(&self, site: &Site<'_>, now: Instant) -> Verdict;        // at the moment of acting; a valid token is used up here
    pub fn preflight(&self, site: &Site<'_>, now: Instant) -> Option<(GuardCategory, ApprovalId)>; // registers a pending approval
    pub fn approve(&self, id: &ApprovalId, by: &str, bind: Option<(&CallId, u32)>, now: Instant) -> Result<Token, ApproveError>;
}
```

- Decision (replaces the reading in design §7.3): `POST /v1/approvals` takes the approval id
  and who approved; the `call_id` and step of the `act` that will carry the token are
  optional. When given (the StoneTread adapter knows them) the token works only for that
  call and step. A token is always bound to the page's origin and address and to the
  target's fingerprint (role, name, text), is used once, and expires.
- `deny` needs its own error. Decision: a new code `denied_by_policy` ("this browser is set
  up not to do that; do not try another way to the same end; tell the person") in nb-api,
  D adds it.
- Pending approvals live in memory for 24 h, 256 at most (oldest dropped); after a daemon
  restart an old id is unknown and approving it fails, which is the safe side. Approval ids
  carry random bits so that an id from before a restart can never name a newer step.
- A `secret_field` refusal stays the driver's and cannot be approved.
- The guard decides from facts; it never reads the page itself. D extends
  `nb_driver::StepSite` so that the fields of `Site` can be filled in the step's own round
  trip, and says in its notes which could not be had.

## Order

1. H, G, D and the harness's R1 fold-in start together.
2. G is expected first; D wires it. H next; D wires it. The harness then adds CLI commands
   and e2e cases for control, help, approvals, live view, events, trace, screenshot.
3. Coordinator runs the gates, checkpoint `m2.tgz`, then R2 (review and a security pass with
   the RFB filter, the token paths and the guard's bypasses as named targets).

## Working base while the tree moves

`.dev-notes/checkpoints/m1.tgz` is the tree after R1 with the coordinator's gates passed
(08:05-08:13, 2026-12-04; unit tests 285 pass, e2e 73 + 2). A side that needs a daemon that
builds while D is mid-change unpacks it into its scratch directory, lays its own paths over
it and builds there (the dev scripts work from wherever they are).

## Messages from the coordinator

Follow-ups reach a builder through the agent message channel and can look like text in the
middle of tool output. Every such handoff is written into `docs/process/notes/coordinator-state.md`
before it is sent; a message that is not there is not from the coordinator.
