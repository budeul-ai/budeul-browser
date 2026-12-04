# M2 control side (nb-daemon, nb-driver, nb-cdp, nb-api): notes

Builder: control (D). State 2026-12-04: built and verified on Chromium in my own container
(`nodeul-browser-ctl`, removed at the end). The first section is what the other sides need
and is as built. Scripts and their outputs are in
`/private/tmp/claude-501/s/554881358648/scratchpad/control/` (`v1` control, `v2`/`v2b`/`v3`
help and short limits, `v4`/`v4b` approvals, `v5` trace, `v6`/`v6c` live, `v7` deny and
trace off, `v8`/`x8` dialogs, `v9`/`v9b` R1 leftovers, `v10` shutdown, `m1` measurements).

## For the other sides

**After the R2 round (2026-12-04) read the section "R2 fixes" at the end first.** It has the
state of every item, the wire changes of that round (new routes `GET /v1/approvals` and
`DELETE /v1/live-tokens/{id}`, error codes `busy` and `bot_check`, the receipt `no_change`,
control reasons `left` and `revoked`, the bound facts of a guarded step) and what e2e has to
add. The tables below were written before that round and are not updated for it: where they
differ, "R2 fixes" is right.

For other owners, from that round:

- G: the daemon asks the guard whether an origin is strict by judging a made-up click on it
  (`Rules::no_pictures_of` in `rules.rs`); a public check of an origin against the strict
  list in nb-guard would say it directly. Seen while proving, yours to judge:
  `link "구매하기"` and `button "12화 구매 300코인"` are `allowed` on a page that is no
  checkout.
- L: the viewer should drop the help request on a `control_changed` whose `from` equals
  `to` with reason `help_withdrawn`, and know the reasons `left` and `revoked`. Two lines of
  mine are in your files, as your notes allowed: `gate.rs` (`opened` and `closed` call
  `Control::connection_opened` and `connection_closed`) and `http/access.rs` (`busy()` uses
  `ErrorCode::Busy`, with its test).
- Reader: `tree::build` takes a third argument (`Answered`, how the server answered for the
  top document); `check_frame` and `BOUND_NAME_CHARS` are `pub(crate)`; `Answered` and
  `CHALLENGE_HEADER` were added beside the table of checks in `tree.rs`.
- Harness: see "What the harness has to add to e2e, and the CLI" in "R2 fixes".
- Doc pass: `docs/design.md` does not have the new routes, codes, receipt and reasons.

### Found outside my files; someone else has to change it

1. **H, `image/openbox.xml`: no left click reaches the browser through the live view.**
   The stanza `<context name="Frame"><mousebind button="Left" action="Press">…` makes
   Openbox 3.6.1 put an asynchronous button grab on the frame window, which is above the
   client window, so every left press anywhere in Chromium's window goes to Openbox alone
   and is never replayed. Pointer moves and keys arrive; clicks do not (neither the page nor
   the address bar takes the focus). Seen with `xev` in the container: `LeaveNotify
   NotifyGrab` at the press, `EnterNotify NotifyUngrab` at the release, no `ButtonPress`.
   It is not the relay, the gate or the Xvnc flags: the same straight to `vnc.sock`.
   Fix: delete the three lines of the `Frame` context; the `Client` context already
   focuses, raises and replays the press. Checked in my container with the file replaced
   before the daemon starts (`ctl.sh` with `CTL_OPENBOX_FIX=1`): a click on "이메일" then
   focuses it and typed keys land there. The live builder's check did not see this because
   its page focuses the field itself. **Everything I report about clicks through the live
   view was verified with this fix in place; on the image as built it fails.**
2. **H, e2e live cases**: keys sent in the same instant as the first click on a newly
   loaded page are lost in Chromium (the page has not taken the focus yet): straight to
   Xvnc, gap 0 ms lost, 20 ms and more arrive, and once the page has the focus no gap is
   needed. `examples/probe.rs input` sends them back to back; a test clicks, waits 100 ms or
   for an update, then types.
3. **L or H, pasting**: `ClientCutText` is Latin-1 and the extended clipboard is refused, so
   pasted text outside Latin-1 arrives garbled: "붙여넣은 글" pasted through the relay became
   `ë¶\u{99}ì\u{97}¬…` in the field. ASCII pastes arrive ("pasted in"). Typed Korean keys are
   not affected. A person who pastes a Korean name or address gets garbage.
4. **G, `crates/nb-guard/src/facts.rs`**: the coordinator decided that `StepFacts` gets the
   guard's reason and the target's context. nb-guard builds `StepFacts` and `TargetFacts`
   with struct literals, so a new field in nb-api breaks its build and I may not edit it. I
   built the wrapper `nb_api::control::GuardedStep { #[serde(flatten)] facts: StepFacts,
   reason, context }`: on the wire it is exactly `StepFacts` with two more optional fields.
   To fold them into `StepFacts` proper, G adds `reason: None, context: None` to its two
   literals (or `..Default`), then `GuardedStep` goes; nothing changes on the wire.
5. **G**: there is no list of waiting approvals. `Guard::pending(id)` needs the id, events
   are not replayed, so a web view that opens late cannot show what waits. `/v1/state` has no
   such field for the same reason.
6. **H, `dev/build.sh`** prints the sizes of `target/<triple>/release/*` even when
   `CARGO_TARGET_DIR` points elsewhere (it printed the M1 binaries' 3.1 MB; this tree's
   daemon is 4,526,760 bytes for aarch64 and 5,206,096 for x86_64).
7. **L**: a `take` from the control scope with `live_token: N` is not checked against the
   live tokens (nb-live has no lookup by id): an id nobody holds gives a HUMAN state in which
   no connection may send input, until release or the idle limit. Harmless; a lookup would
   let me answer 400.

8. **H, after the real-site fixes (10:57)**: four new pages in `fixtures/real/` need their
   README entries and five e2e cases; the list is under "Real-site fixes" below. Fix 1 (a
   click on a link under its own `::after`) has no unit test and is pinned only by its e2e
   case.

### Routes and bodies

All JSON bodies are types of `nb_api::control` and `nb_api::tools`. Every refusal is
`{ok: false, error: {code, message}}`. "control" is the control token or the control socket.

| route | who | request | answer |
|---|---|---|---|
| `GET /v1/state` | control | | `StateResponse {control, since_ms, holder?, holder_live_token?, help?, browser, tabs[], last_human?}` |
| `POST /v1/control/take` | control, or a `controller` live token as Bearer | `ControlRequest {by?, note?, live_token?}`; the body may be empty | `StateResponse`; 409 `wrong_state` in HUMAN; 403 `forbidden` for a viewer's live token |
| `POST /v1/control/release` | the same | `{by?, note?}` | `StateResponse`; 409 `wrong_state` unless HUMAN; 403 for a live token that does not hold the browser |
| `POST /v1/control/pause`, `/resume` | control | `{by?}` | `StateResponse`; 409 `wrong_state` (pause only from AGENT, resume only from PAUSED) |
| `GET /v1/events` | control | | `text/event-stream` of `DaemonEvent`, `Cache-Control: no-store` |
| `POST /v1/live-tokens` | control | `LiveTokenRequest {role, label, ttl_s?}` | `LiveTokenResponse {token, id, role, label, expires_at_ms}`; 400 for no label, a label over 80 characters, `ttl_s` outside 1..=3600 |
| `GET /live/`, `GET /v1/live`, `GET /v1/live/state` | a live token (nb-live checks it) | | nb-live's; on TCP and the control socket only |
| `POST /v1/preflight` | control | `PreflightRequest {call_id, arguments}` (the arguments of the `act`) | `PreflightResponse {steps: [PreflightStep]}`; 409 `human_in_control` or `paused` |
| `POST /v1/approvals` | control | `ApprovalRequest {approval_id, approved_by, call_id?, step?}` | `ApprovalResponse {token, expires_at_ms}`; 404 `invalid_argument` for an id that is unknown, expired or used; 400 for `call_id` without `step` or the reverse, an empty `approved_by`, a step of 0 |
| `GET /v1/trace/{call_id}` | control | | `TraceRecord` as JSON; 404 `invalid_argument` |
| `GET /v1/trace/{call_id}/before.jpg`, `/after.jpg` | control | | `image/jpeg`, `no-store`; 404 `invalid_argument` |
| `GET /v1/screenshot[?tab=tN]` | control | | `image/jpeg` of the page's viewport (no browser UI), quality 80; 409 `human_in_control` in HUMAN; 400 for another parameter |
| `POST /v1/tools/request_help` | agent | `{call_id, arguments: {reason, message}}` | `ToolResponse<HelpData>` |

The agent socket serves none of these but the tool: everything else there is 403 `forbidden`
("the agent scope may only call /v1/tools/"), the live view's paths included. A live token on
any route but take, release and the live view's own is 401. The control socket serves the
live view too, and still wants a live token for `/v1/live` and `/v1/live/state`.

### Control (design §6.1)

- States `agent`, `help_requested`, `human`, `paused`. `take`: AGENT, HELP_REQUESTED, PAUSED
  to HUMAN. `release`: HUMAN to AGENT (always AGENT, also when the agent was paused before).
  `pause`: AGENT to PAUSED. `resume`: PAUSED to AGENT. Everything else 409 `wrong_state`:
  "김철수 has the browser already; it is handed back first", "nobody has the browser to hand
  it back (the state is agent)", "the agent can be paused only while it has the browser (the
  state is human)", "the agent is not paused (the state is human)".
- `by` is optional (absent: "a person"); with a live token the holder is the token's label
  and a `by` in the body is ignored. `note` (500 characters at most) of a release is what
  `request_help` returns.
- Tools while a person has the browser: HTTP 200, `ok: false`, `human_in_control` ("a person
  has the browser") or `paused` ("a person paused the agent"), at once and without a turn.
  In HELP_REQUESTED only `snapshot` works; the rest is `human_in_control` "the browser waits
  for the person who was asked for help; only snapshot works until then".
- A batch that runs when a person takes control ends after its current step:
  `human_in_control`, the steps left `not_run`, no observation (measured: take at 0.71 s of
  `[click, wait 1500, …]`, the call answered at 1.52 s).
- On leaving HUMAN or PAUSED every ref and kept outline is dropped; an old ref is
  `stale_ref`. The first tool result after it begins with one line, once:
  `[control] 김철수 had the browser from 2026-12-04 01:05:32 to 01:05:34 UTC (2 s); every ref
  from before is gone and the page may have changed`; for a pause `… had paused the agent
  from … to … UTC (1 s); every ref from before is gone`; for an idle release `… (4 s) and did
  not hand it back: it came back when they sent no input; …`.
- Idle: a person who holds the browser and sends no input through the live view for
  `NODEUL_BROWSER_CONTROL_IDLE` seconds loses it (`control_changed` reason `idle`, `by`
  absent, `last_human.ended: "idle"`). Every key, pointer and clipboard message of the
  holding token re-arms it; watching does not. A take without a live token is idle from the
  take. Measured with 6 s: input every 2 s for 14 s kept it, release 6.1 s after the last.
- In memory: AGENT after a restart.

### request_help (design §4.6)

- Arguments `{reason: sign_in | two_factor | captcha | payment_auth | other, message}` (1 to
  1,000 characters). Refused like any tool in HUMAN, PAUSED and HELP_REQUESTED.
- It ends with `ok: true` and `data.outcome`:
  `handed_back {by, waited_ms, note?}` (a person took and released),
  `left_idle {by, waited_ms, idle_ms}` (took and lost it to the idle limit),
  `nobody_came {waited_ms}` (`NODEUL_BROWSER_HELP_TIMEOUT`; not an error).
  Text: `[help] 김철수 handed the browser back after 13 s · note: "로그인했어요"` and "Every ref
  is gone; take a new snapshot before acting."; `[help] nobody took over within 5 s`. When a
  person had the browser the `[control]` line stands before it, and the next result has no
  second one.
- Cancel (`POST /v1/cancel`, or the client hangs up and no other client waits on the id):
  `cancelled` "stopped on request"; before a take the state goes back to AGENT (reason
  `help_withdrawn`), after a take the person keeps the browser. A hang-up withdraws within
  0.2 s.
- Journaled like `act`: the same `call_id` while it waits joins the wait; after it ended the
  journal answers and nobody is asked again; other arguments, or an `act` under the id:
  `call_conflict`; never ended before a restart: `browser_restarted`.
- It holds no turn: `snapshot` answers during the wait. Nothing in the HTTP layer ends it
  before its timeout (verified pending 13 s with the 10 s head limit; the limits apply to
  reading a request, not to answering one).
- Shutdown: `cancelled` "the browser service is stopping".

### Events

`GET /v1/events`: `: subscribed` at once, `: alive` every 15 s, each event as
`event: <type>` and `data: <DaemonEvent>`. Types: `help_requested {reason, message, at_ms}`,
`control_changed {from, to, by?, reason, at_ms}` with reason `help_requested`,
`help_timeout`, `help_withdrawn`, `take`, `release`, `idle`, `pause`, `resume`,
`approval_needed {call_id, facts, at_ms}`, `browser_restarted {restarts, at_ms}`,
`lagged {missed, at_ms}`. No replay: a subscriber hears what happens after it subscribed.
8 streams at most (one more closes the oldest); a subscriber 256 events behind gets
`lagged` and goes on. Streams are outside the head and body limits and the oldest-idle
eviction, and end at shutdown.

### Live view

`nb_live::router` is merged on the TCP port and the control socket, outside `authorize` and
`limit_body`; connections are served with upgrades and `TCP_NODELAY`; `/v1/live` URIs and
queries are never logged (no query string of any route is: 0 lines with `?` in a debug log of
the live, approval and control scripts). The daemon's gate tells nb-live who may send
(`holds_input` in `/v1/live/state`). At shutdown the display closes and every live
connection gets close 1001 "the display closed the connection".

Xvnc now starts with `-SendCutText=0 -SendPrimary=0 -AcceptCutText=1 -AllowOverride=
-AcceptSetDesktopSize=0 -UseBlacklist=0`. Found on TigerVNC 1.15.0: with the default
`AllowOverride` (`desktop,AcceptPointerEvents,SendCutText,AcceptCutText,SendPrimary,
SetPrimary`) anyone who can read the xauthority file turns the clipboard back on with
`vncconfig -set SendCutText=1`; with `-AllowOverride=` every `-set` fails ("Setting param
SendCutText=1 failed", checked in the running container). `-noclipboard` would close the
same door and pasting in with it. `-SendPrimary=0` closes the second way out (the primary
selection).

### Approvals (design §7)

- The guard is asked before every step that changes something, with the page as it is in
  that round trip. A step it stops is `failed` with
  `approval_required`: `step 2 is payment ("결제하기" in the target's name) and needs a
  person's approval`; with a refused token the token's sentence stands first (`the approval
  token was already used for a step; step 2 is …`, `… expired; …`, `… was given for another
  call; …`, `the approval is not a token this browser issued; …`);
  `page_changed`: `what was approved is not what step 2 would act on now (it differs in:
  address, document, element); the approval was not used`;
  `denied_by_policy`: `step 2 is payment ("결제하기" in the target's name), which this browser
  does not do`. On a strict origin the clause reads `"localhost", the page's origin, is on
  the strict list`.
- The step's `approval` field in `data.steps[]`, the `facts` of `approval_needed` and each
  preflight step are a `GuardedStep`: `{step, origin, url, title, target? {role, name,
  text?}, category?, approval_id?, reason?, context?}`. `reason` is the clause with the rule
  (`"결제하기" in the target's name (rule payment/final-ko)`), `context` what stands around
  the target (`노들 뮤직 프리미엄 · 월 10,900원해지`; for a dialog, its message). A denied step
  has the same without `approval_id`, and no event. The text line:
  `[approval] a143911029903735 waits for a person: payment · button "결제하기" · page
  "주문/결제 - 노들마켓" · http://127.0.0.1:18080 · because "결제하기" in the target's name
  (rule payment/final-ko)`, with ` · around it "…"` before `because` when there is context.
- `POST /v1/approvals {approval_id, approved_by}` gives a token (`nbt_` and 64 hex) once;
  with `call_id` and `step` it works only for that step of that call. It goes into the
  `approval` argument of an `act` with a new `call_id`. A token opens one step once, on the
  document it was approved on: a reload or a changed address is `page_changed`.
- A step that ran under an approval says so first among its receipts:
  `{"type": "approved", "approval_id": "a…", "by": "김철수"}`, in the text
  `2 click e9 ok -> approved by "김철수" (approval a…); navigation, …`. It is in the journal
  and the trace with the result. **New receipt type on the wire.**
- The token is never journaled, traced or logged: the journal's fingerprint of an `act`
  leaves the value out (the same call with another token replays; with and without a token
  differ, `call_conflict`), the trace holds results only, the log has rule and approval id.
- `POST /v1/preflight`: per step `verdict` `allowed`, `approval_required` (with the
  `approval_id` the later `act` will stop with), `denied`, or `unknown` with `why` ("step 2
  comes first and may change the page"): only the steps up to the first one that changes the
  page are judged against the page as it is. Nothing is touched.
- Facts supplied to the guard: all it asks for (document, node, context, frame origin, form
  name, action origin, method, field kinds, submit text, `href`, `download`, the dialog's
  kind, message and answer). Not to be had: `context` where no dialog, row, list item or
  group surrounds the target; a document id for a step without a page (`tab new` with no
  tab); a `goto` is `Other` with the page it leaves (the guard has no field for where it
  goes). Enter in a `textarea` or in content edited in place is `Other`. Enter outside a
  form passes the text of the nearest button after the field (within six ancestors).

### Trace and screenshot (design §11)

- One record per `act` that had its turn: `TraceRecord {call_id, caller?, started_at_ms,
  elapsed_ms, url_before, url_after, steps, error?, snapshot_id?, screenshots[]}`; `steps`
  are the result's (texts cut, secrets `<hidden>`). Pictures `before.jpg` and `after.jpg`:
  the page's viewport, JPEG quality 50, about 29 KB each on the form fixture.
- `/data/trace` is 0700, files 0600, one directory per hour; swept to 7 days and 1 GB when
  something is written. A person's time is one line in `human.jsonl`, no pictures.
- No picture while a person has the browser; an act a person took over has `before.jpg`
  only; the first act after a hand-back has `after.jpg` only; an act refused before its turn
  (paused, HUMAN) leaves nothing.
- `NODEUL_BROWSER_TRACE=0`: nothing is written, both routes are 404 "this browser keeps no
  trace (NODEUL_BROWSER_TRACE=0)"; `GET /v1/screenshot` still works. Files of an earlier run
  stay where they are.

### Settings (names final)

| variable | default | accepts |
|---|---|---|
| `NODEUL_BROWSER_HELP_TIMEOUT` | 600 s | 1..=86400 |
| `NODEUL_BROWSER_CONTROL_IDLE` | 600 s | 1..=86400 |
| `NODEUL_BROWSER_APPROVAL_TTL` | 300 s | 1..=3600 (the guard's parser) |
| `NODEUL_BROWSER_TRACE` | 1 | 0 or 1 |
| `NODEUL_BROWSER_GUARD_{PAYMENT,PUBLISH,DESTRUCTIVE,ACCOUNT_CHANGE,FILE_TRANSFER}` | ask | ask, allow, deny |
| `NODEUL_BROWSER_GUARD_STRICT_ORIGINS` | the guard's list | hosts, comma separated |

A bad value stops the daemon at start with `VARIABLE: problem`.

### What changed on the wire for the CLI and MCP

- New tool `request_help`; it may block for `HELP_TIMEOUT` seconds, so a client's own
  timeout must be longer.
- `act`: argument `approval` (the token); `data.steps[].approval` (a `GuardedStep`);
  receipt type `approved`; error codes `approval_required`, `page_changed`,
  `denied_by_policy`, `human_in_control`, `paused` on tools, `wrong_state` on control routes.
- Result texts may begin with a `[control]` line; the `control:` of a `[view]` line can now
  be `help requested` beside `agent`; `[approval]` and `[help]` lines as above.
- **`data` keeps page strings exactly; only `text` and `error` are sanitised. An adapter
  must not show a `data` string unescaped.**
- Outlines now keep control characters of names as `\u{1b}`, `\u{7}`, `\u{0}`, `\u{9b}`
  instead of dropping them (the driver dropped them, not Chromium; titles reach us with
  spaces in their place already).
- Calls ended by shutdown: `cancelled` "the browser service is stopping"; a call that
  arrives while the daemon stops gets the same and is not journaled. A cancel that arrives
  when every step has run is not reported: the result is what the steps did.

### What an end-to-end test of each feature has to do

- Take during a batch: `act [click, wait 1500, click, …]`, take 0.7 s in; expect
  `human_in_control`, later steps `not_run`, no `data.snapshot`.
- Refusals: in HUMAN each tool answers 200 `human_in_control` in well under 1 s;
  `/v1/screenshot` 409.
- Hand-back: a ref from before is `stale_ref`; the first result starts with `[control] `;
  the second does not.
- Idle: `CONTROL_IDLE` short, take with a controller token, send nothing; `control_changed`
  with `reason: idle`; then keys through the relay every few seconds keep it.
- Help: subscribe, call `request_help` on one connection, take and release with a note on
  another; `handed_back` with the note. With a short `HELP_TIMEOUT`: `nobody_came`, `ok:
  true`. Cancel by id: `cancelled`. Same id again: the same body, no second
  `help_requested`.
- Approvals: `shop/checkout.html`, check the box, click "결제하기": `approval_required`,
  `approval_needed` with the same id; approve; a new `act` with the token reaches
  order-complete and its click has the `approved` receipt; the token again:
  `approval_required` with a new id; with `?coupon=WELCOME10` loaded after approving:
  `page_changed`; `NODEUL_BROWSER_GUARD_PAYMENT=deny`: `denied_by_policy`, no event.
- Trace: after an `act`, the record and both pictures (JPEG magic `ff d8`); take, act
  (refused), release, act: that record has `after.jpg` only.
- Live input: needs item 1 above fixed. Navigate to a form, take with a controller token,
  click a field through the relay, wait, type; a viewer's same messages change nothing; in
  AGENT nobody's do.
- New slow cross-site frame: a page that adds an `iframe` to `ORIGIN_B/slow?ms=20000`
  (no fixture has one; I used pages of my own, `pages/new-frame.html` and `born-slow.html`
  in the scratch directory): the iframe line ends ` [still loading]`, a snapshot answers at
  once, steps on the top page take what they take beside the R1 slow frame.

### Existing e2e cases against this build (default policy `ask`, trace on)

All 98 cases of `tests/e2e`, run from the host against my container (`e2e.sh`,
`e2e.final.out`): 95 pass, 3 fail, each for a reason outside the daemon's faults:

- `api::a_download_is_an_event_not_a_navigation`: the CSV link is `file_transfer` now:
  `approval_required` ("내려받기" in the target's name, rule `file/ko`). Passes with
  `NODEUL_BROWSER_GUARD_FILE_TRANSFER=allow`.
- `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed`: "주문 취소" is
  `destructive` now. With `…_DESTRUCTIVE=allow` it fails on `the page shows "클릭 1"`
  alone: that check cannot hold (Deviations); `누름 1, 뗌 1` holds.
- `http::every_refusal_is_a_json_error_body_on_tcp_and_on_the_agent_socket`: pins 404 for
  `request_help`, which exists now (400 for an empty body).

`frames::nested_frames_on_both_sides_of_an_origin_boundary` failed 3 of 4 runs before
decision 18 and passes since (6 of 6, then in the full run). The restart cases
(`tests/restart.rs`) were not run: they stop and start the container themselves.

## Real-site fixes

Five findings from Naver Map (`docs/process/notes/coordinator-state.md`, 10:57), all in nb-driver.
Reproduced first in my container from `localhost/nodeul-browser:realsite` as built (CLI as
uid 65534), then fixed and checked in the same image with this tree's daemon copied in. The
tag was not rebuilt or removed. Load on the real site from me: two loads of
`map.naver.com/p/search/노들섬` (one before, one after) and three clicks; no sign-in, no
block page met. Outputs: `scratchpad/control/real/` (`before.*`, `after.*`, `i1.out`,
`i2.out`). A recording of the real page is there too (`naver-map.rec.json`) and is not in
the repository.

### What each was and what was done

1. **`click` on the place name: `obscured` "is covered by nothing".** The button is
   `<a role="button" class="place_thumb">` whose own `::after` (`content: ""; position:
   absolute; inset: 0`) lies over it. `DOM.getNodeForLocation` answers with the
   pseudo-element (`pseudoType: after`), and `DOM.resolveNode` makes a `CSSPseudoElement` of
   it, which is no node in script: `nodeType` is undefined and `parentElement` too, so
   `elementOf(hit)` was undefined and `reaches()` said "nothing". The coordinator's guess
   was right. The frame is not the cause: "Naver Place Search" (`pcmap.place.naver.com`) is
   same-site and runs in the page's own process; the same happens in any document, and with
   Bootstrap's `.stretched-link` (a link whose `::after` covers its card).
   Fix (`page.js`, `elementOf`): a `CSSPseudoElement` stands for its `element`, the element
   a click on it goes to. Every helper that takes a hit node goes through `elementOf`
   (`reaches`, `cover`, `coverNamed`).
2. **48 `- group` lines under the map.** Each map tile is `<div draggable="false"><img
   alt=""></div>`. Chromium 156 calls any element with a `draggable` attribute a `group`
   (checked: `draggable="true"` and `"false"` both, `unselectable` and `user-select` not),
   and the picture without a description is left out, so the line had no name, no ref and
   nothing under it. Fix (`tree.rs` `collect`, `roles.rs` `says_nothing_when_empty`): a node
   of role `group`, `list`, `listitem` or `paragraph` without a name, without a ref and with
   nothing inside is not written. It is not in the tree, so `find`, `extract` and the three
   snapshot modes agree. Cells, separators, canvases and live regions stay when empty.
3. **`[above] 0 px more: 2 links`.** Two skip links (`본문 바로가기`, `주 메뉴 바로가기`) are
   placed at `top: -30px`, before the start of the document, until one has the focus. They
   are above the view, and no scrolling shows them. Fix (`render.rs`): what ends at or
   before the first line of the page (`rect.y1 <= 0`) is not counted as left above. `find`
   and mode `full` list them as before (`find` says `900 px above` for one when the view is
   at 900; a click on one answers `not_visible`, as before).
4. **Markers with a ref answer `not_visible` "has no area to click".** A marker is
   `<div style="cursor: pointer">` of size 0 by 0 around an absolutely placed
   `div.StyledMarker` of 28 by 28: the element with the pointer has no box, what it shows
   is outside it. Fix (`element.rs` `point` and `part`, `page.js` `part`): when the element
   has no box of its own, the click point is taken from the first element inside it that
   has one (document order, through open shadow roots, 200 elements looked at at most),
   which is scrolled into view first; the hit test is as for any other point, so a marker
   under another marker or under a panel is `obscured` and says by what. An element with
   nothing boxed inside still answers `not_visible` "has no area to click".
5. **`button "운영 중21:00에 운영 종료"` over `text "운영 중 21:00에 운영 종료"`.** The parts
   are `<span>`s set apart by a margin with no white space between them in the markup, so
   Chromium's name runs them together; the text below came from the driver's own reading of
   the text nodes, which puts a space where the page draws a gap. The two were compared as
   written, so the text was not seen as a repetition. Fix (`tree.rs` `finish` and
   `spaced`): a text child that is in the name once white space is left out of both is not
   written, and where the text has more white space than that part of the name, the name
   takes the text's (`button "운영 중 21:00에 운영 종료"`). A name with more gaps than the text
   stays (the weather button: `흐림 8° 기온 미세 보통 초미세 나쁨`). A label of its own that
   says something else keeps its text child.

### Outline of `map.naver.com/p/search/노들섬` (window 1280 by 800, as the CLI prints it)

| mode | before (`:realsite` as built) | after |
|---|---|---|
| viewport | 176 lines, 6,113 bytes (4,979 characters), 48 `- group` | 119 lines, 5,370 bytes (4,393), none |
| full | 328 lines, 10,952 bytes (9,200), 70 `- group` | 244 lines, 9,797 bytes (8,330), none |
| interactive | 215 lines, 9,996 bytes (7,915) | 215 lines, 10,086 bytes (8,145) |

Two loads eleven minutes apart; the page was the same search with the same results. The
interactive outline never had the groups and grew by the spaces in names. After: no
`[above]` line; `button "노들섬 복합문화공간"`, `button "운영 중 21:00에 운영 종료"` without a text
child. `click` on `button "노들섬"`: ok, "navigation within the document …/place/1640249712",
the frame "Naver Place Entry" appears. `click` on the marker "노들섬헬기장": ok,
…/place/1194311649, heading "노들섬헬기장". Two other markers answered `obscured` and were
covered: one lay under another marker (`covered by img "플레이스"`), one under the entry
panel that had opened (`covered by div.sz9pg`); `document.elementFromPoint` said the same.

Time of a click and of the 8-step fill batch on form-post with the trace on, n=20, as in
Measurements: 361.5 ms (354 to 367) and 404 ms (388 to 411); before the fixes 360.5 and
401.5. The time of a snapshot on the real page was not measured.

### Fixture pages and tests

New pages in `fixtures/real/` (a new directory, as R1 did with `fixtures/r1/`; nothing that
was there is changed, the README is the harness's):

| page | what it has | status line |
|---|---|---|
| `real/stretched-link.html` | `button "노들섬 사진"` (a picture link under its own `::after`), `link "노들서가"` (its `::after` covers the card) | `사진 열림: 노들섬`, `장소 열림: 노들서가`; at first `아직 누르지 않았습니다.` |
| `real/map.html` | `application` with 15 tiles and 3 markers of size 0 (`노들섬`, `노들서가`, and one with a title only, `노들섬 라이브하우스`) | `고른 곳: 노들섬` and so on; at first `아직 고르지 않았습니다.` |
| `real/skip-links.html` | two skip links at `top: -30px`, a link `공지사항 보기`, 2,238 px tall, `button "맨 아래 버튼"` | `맨 아래 버튼 완료` |
| `real/joined-names.html` | five buttons: two of two spans, one with a picture before them, one with text drawn out of sight, one with an `aria-label` | `눌렀습니다` |

Tests in nb-driver (119 now), each fails with its fix switched off (checked one by one):

| fix | test | data |
|---|---|---|
| 2 | `snapshot::tests::the_tiles_of_a_map_are_not_lines_of_its_outline` | `real-map.json`, `real-map.full.txt` |
| 3 | `snapshot::tests::what_no_scrolling_shows_is_not_counted_above_the_view` | `real-skip-links.json`, `.viewport.txt` |
| 4 | `steps::tests::an_element_of_no_size_is_clicked_at_what_it_shows` | `real-map.json`, a scripted browser |
| 5 | `snapshot::tests::a_name_the_browser_ran_together_gets_the_gaps_the_page_draws`, `tree::tests::a_name_takes_the_gaps_of_the_text_that_says_the_same` | `real-joined-names.json`, `.full.txt` |
| 1 | none in nb-driver | |

**Fix 1 has no unit test that fails without it.** The fix is one line of the page script,
and nb-driver's tests script the page script's answers; there is no JavaScript engine in
the test set-up. The proof is on Chromium: with the image as built both clicks on
`real/stretched-link.html` answer `obscured` "is covered by nothing", with the fix both are
ok and the status line says so (`before.fx.*`, `after.fx.run.txt`). It needs the e2e case
below to be pinned.

The recordings were made with a copy of `testdata/record.py` pointed at my container
(`scratchpad/control/real/record.py`); format and browser (Chrome/156.0.8078.114) as the
others.

### What the harness has to add to e2e (and to `fixtures/README.md`)

On ORIGIN_A, window as in the other cases:

1. `real/stretched-link.html`: `click` `button "노들섬 사진"` is ok and the page shows
   `사진 열림: 노들섬`; `click` `link "노들서가"` is ok and the page shows `장소 열림: 노들서가`.
   (As built: `obscured`, "is covered by nothing".)
2. `real/map.html`, snapshot `viewport` and `full`: no line that is `- group` alone; under
   `application` exactly three lines with `clickable`.
3. `real/skip-links.html`: at the top the head has no `[above]` line and has
   `[below] 1,525 px more: 1 heading, 1 button`; after `scroll by 900` it has
   `[above] 900 px more: 1 heading, 2 links` (not 4 links); `find 바로가기 --role link` has
   both skip links.
4. `real/map.html`: `click` on each of the three `generic … clickable` lines is ok and the
   page shows `고른 곳: 노들섬`, `고른 곳: 노들서가`, `고른 곳: 노들섬 라이브하우스`. (As built:
   `not_visible`, "has no area to click".)
5. `real/joined-names.html`, snapshot: `button "노들섬 복합문화공간"`,
   `button "운영 중 21:00에 운영 종료"`, `button "사진 노들서가 문화시설"`,
   `button "날씨 흐림 7° 기온 미세 보통"`, `button "길찾기 열기"`; the only `- text` line under
   the list is `text "출발 도착"`.

Nothing changed on the wire. What a check written against the old outline may trip over:
names of buttons and links now have the gaps the page draws; a `- text` line that repeated
its parent's name is gone; nameless empty `group`, `list`, `listitem` and `paragraph` lines
are gone; `[above]` no longer counts what is before the start of the page.

### Decisions and limits of these fixes

- The pages are new files in `fixtures/real/`. The handoff asks for a fixture page per fix
  and tells me to stay in nb-driver; R1's driver fixes went the same way (`fixtures/r1/`,
  folded into the README and e2e by the harness). `real/map.html` serves fixes 2 and 4,
  which are one widget on the real page; each has its own test.
- Fix 2 drops four roles when empty and nameless. An empty heading, an empty `status` and
  the like are still written.
- Fix 3 is about above only. What is left or right of the page's start is still counted in
  `[beside]`, which says "snapshot mode full lists them".
- Fix 4 takes the first boxed element inside. If that one is covered and a later one is
  free, the answer is `obscured`.
  It does not reach an element with `display: contents` (a link around a box, say): that
  one has no rectangle at all and is refused before the click point is looked for, with
  `not_visible` "is not shown on the page" (checked on a page of my own). Not one of the
  five; it is the same kind of gap.
- Fix 5 compares without white space, so a text child that only by chance reads like a
  part of a label ("into" under a button labelled "Sign in to …") is taken for a
  repetition and not written. The rule it extends (`name.contains(text)`) is as loose.

### Seen on the same page and not changed

- `application [ref=…] hint="25388.png"`: the hint of the nameless map is the file name of
  its first tile.
- `[hidden: 12 above, 68 below, 1 beside]` on the map counts markers the map keeps far
  outside its box; nothing scrolls a map to them.
- A cover without a name is said by its class (`covered by div.sz9pg`).
- `button [ref=…]` without name or hint in every list item of the place frame (an icon
  drawn by CSS).
- `combobox … hint="input_search1796349575286"`: an element id as a hint.

## Decisions

1. A transition the state does not allow is 409 `wrong_state` (new code), with a sentence
   that says the state.
2. `by` is optional; a live token's label wins over the body.
3. `release` always goes to AGENT; a pause that a take interrupted is over.
4. `left_idle` is its own help outcome: the agent must check whether the thing was done.
5. The result of `request_help` carries the `[control]` line, so the next result has none.
6. Events are not replayed and not kept; 8 streams; 256 events of lag.
7. `GuardedStep` wraps `StepFacts` instead of new fields in it (item 4 above). `context` of a
   dialog step is the dialog's message. Denied steps carry reason and context too.
8. The reason reads `"<matched>" in <where> (rule <id>)`; for the strict list `"<host>",
   <where>, is on the strict list (rule strict/…)`. The matched words are printed quoted.
9. The journal's fingerprint of an `act` ignores the token's value and keeps whether one was
   given.
10. Enter in a `textarea` or editable content is `Other`. Known miss: a chat box that sends
    on Enter from such a field is not guarded.
11. The implied send button of an Enter outside a form is the first button after the field
    in the nearest of six ancestors; "any button nearby" made Enter in "주문 메모" a
    destructive step because "주문 취소" stands before it.
12. A release a dialog swallowed (A8): Chromium drops input while a dialog is open. The
    driver keeps the release (4 at most per tab) and sends it when the dialog has closed,
    at the point of the press, so the page gets `mouseup` and the `click` the step asked
    for. There is no trusted release on the pressed element without a click (table below).
    Not sent while a person has the browser: their next click or key releases it.
    **Changed in the R2 round (wiring finding 1):** the kept release now goes out as the
    right button (last row of the table below), so the page gets `mouseup` and `auxclick`
    and no `click`, whichever way the dialog was answered. Measured through `act`:
    누름 1, 뗌 1, 클릭 0, no button left down.
13. The "before" picture is waited for (150 ms at most, then given up) before the first
    step, because `Page.captureScreenshot` is asynchronous: without the wait the picture of
    a `fill` showed the field filled.
    **Changed in the R2 round (wiring finding 5):** the picture an act left is the next
    act's picture before when nothing ran in between; see "R2 fixes", W5.
14. With the trace off nothing is deleted; who wants old pictures gone removes
    `/data/trace`.
15. Xvnc: `-AllowOverride=` rather than `-noclipboard`; `-SendPrimary=0` added.
16. Control characters stay in names and are escaped where text is written.
17. An approved step says who approved it as a receipt, so journal and trace have it
    without a second record; the log has only the approval's id.
18. Before a press goes to an element in a frame of another process, the tab draws twice
    (`requestAnimationFrame` twice in the top document, 100 ms at most; helper `drawn` of the
    page script). Found through the trace: Chromium hands a press to the frame it last drew
    under the point, and a picture of the screen holds the next frame back, so a click that
    had just scrolled its target into view went to where the frame was before and was lost.
    The same can happen without a picture on a page that draws slowly; M1 had no wait there.
    `frame-nested.html`, a click that has to scroll, a `GET /v1/screenshot` just before it
    (`x12.out`):

    | target | before | after |
    |---|---|---|
    | button in a same-process frame inside a cross-site frame | 3 of 10 arrived | 20 of 20 |
    | button in a cross-site frame inside a same-process frame | 5 of 10 | 20 of 20 |
    | top page, same-process frame, cross-site frame in view | 10 of 10 each | unchanged |
    | any of them without a picture, or already in view | 10 of 10 each | unchanged |

    Capturing "from the view" instead of the surface changes nothing (3 and 4 of 10).

A8, what Chromium 156 does with a release after a `mousedown` that opened a dialog
(`r1/dialog-mousedown.html`, CDP `Input.dispatchMouseEvent`):

| release | page sees |
|---|---|
| none | 누름 1, 뗌 0, 클릭 0 |
| same point, clickCount 0 or 1 | `mouseup` and `click` on the button: 누름 1, 뗌 1, 클릭 1 |
| elsewhere | `mouseup` elsewhere, `click` on the common ancestor; the button gets neither |
| same point, button none | nothing |
| same point, right button | `mouseup` and `auxclick`, no `click` |

## Deviations

- `GuardedStep` instead of fields in `StepFacts` (decision 7; the wire is as decided).
- After a `mousedown` dialog the page gets a `click` (decision 12): the e2e check
  `s.lacks("클릭 1")` in `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed`
  cannot hold with real input; `누름 1, 뗌 1` and "no button held" hold.
- The awaited "before" picture costs about 45 ms on every traced `act` (Measurements).
- `Receipt::Approved` is a new receipt type nobody asked for by name (decision 17).
- A click or hover into a frame of another process waits for the tab to draw (decision 18):
  about 13 ms more than a click on the top page. It is a change to M1's input path.

## Limits

- Left clicks through the live view do not arrive on the image as built (item 1).
- No list of waiting approvals (item 5). Approvals, tokens and the control state are in
  memory.
- An approval is for one loaded document: reload the page and it is `page_changed`.
- `context` of a table row joins cell texts without a space (`…10,900원해지`).
- A `goto` is not judged by where it goes.
- Pasted text outside Latin-1 is garbled (item 3).
- A tab that is not drawn pays 150 ms per traced `act` and gets no "before" picture.
- The first step after a frame began to load takes 2 s though it reports "settled after
  1 s", and a `goto` to a page born with a frame that never answers waits its 10 s
  ("still busy after 10 s"); both as since R1, seen again with a new frame.
- With the trace off, files of earlier runs stay (decision 14).
- Decision 18 waits for two drawn frames, which is a sign that the browser knows where the
  frame is, not a guarantee; there is no CDP call that says so.
- Once, in 33 runs of "click a field through the relay, then type hello", the field read
  `h` right after the release; 31 later runs (15 of them read at once and again 0.5 s
  later) gave `hello`. Not explained. A test should wait a moment before it reads.

## Verified on Chromium

Container `nodeul-browser-ctl` from `localhost/nodeul-browser:dev` with this tree's daemon,
port 17315, loopback open, fixture server inside; tools as the agent token over TCP, the
socket checks as uid 65534 and as the daemon's user.

- Control: every line of "Control" above (`v1.out`, `v3.out`, `v7.out`).
- Help: handed back after 13 s, nobody came (5 s), left idle, cancelled before and after a
  take, joined and replayed calls, `call_conflict`, hang-up (`v2.out`, `v2b.out`, `v3.out`).
- Events: a subscriber saw each change; heartbeat `: alive` (`v9.out`).
- Approvals: preflight; stop, approve, run, token again, `page_changed` after the coupon
  and after a reload; binding to call and step; malformed and expired tokens; publish by
  Enter and by click; row binding on "해지"; file transfer; strict origin; `deny`
  (`v4.out`, `v4b.out`, `v3.out`, `v7.out`).
- Trace: record and pictures, none while HUMAN, "after" only after a hand-back, nothing for
  a refused call, modes 0700 and 0600, trace off (`v5.out`, `v7.out`); "before" shows the
  empty field and "after" the filled one (`before.jpg`, `after-live.jpg`).
- Screenshot: control only, 409 in HUMAN, works with the trace off.
- Live, with the Openbox fix: a viewer's click and keys change nothing; the controller's
  click focuses the field and "hello" arrives; pasted ASCII arrives; nothing comes out
  (no ServerCutText in 2 s); after release nothing arrives; a control-scope take naming the
  token lets it type, one without a token lets nobody; types 251 and text messages close
  1008 and 1003; `vncconfig -set` fails (`v6.out`, `v7.out`). Without the fix: clicks lost.
- Sockets: the agent socket answers 403 to every live and control path, `/healthz` 200;
  the control socket is closed to uid 65534 (`v7` output above).
- R1 leftovers: `[still loading]` on a new and on a born-slow cross-site frame; 40 cancels
  around the end of a step: 13 `cancelled` with the step failed, 27 `ok`, none cancelled
  with every step ok; shutdown with a running act, one waiting behind it, a pending help,
  two live connections and a subscriber: all three calls `cancelled` "the browser service
  is stopping", live closed 1001, stream ended, `podman stop` 0.22 s, `stopped ms=47`
  (`v9.out`, `v10.out`).
- A8: mouse `누름 1, 뗌 1, 클릭 1`, no button held after, next click works; key
  `Enter: 떼어짐` (`v8.out`). Since the R2 round the mouse line is `누름 1, 뗌 1, 클릭 0`
  (see "R2 fixes", W1).
- Log at debug level after the live, approval and control scripts: 530 lines, none with a
  token value (agent, control, both live tokens), `nbt_`, 64 hex in a row or a `?`.

Not verified: x86_64 beyond the build; the viewer page driven by a person's browser from
outside the container; TLS in front; a real sign-in; `browser_restarted` while a help call
waits (unit test only); the 1 GB cap on a real disk (unit test only).

## Measurements

Method of `r1-response-driver.md`: form-post fixture, n=20, the daemon's `elapsed_ms`,
median (min to p90); dev container, Chromium 156; script `m1.py`. M1 after R1: click 315 ms,
8-step fill batch 351.5 ms.

| final build | trace off | trace on (default) |
|---|---|---|
| one `click`, no navigation, observe none | 315 ms (309 to 318) | 360.5 ms (346 to 366) |
| of it outside the 300 ms wait | 9 ms | 53.5 ms |
| 8 `fill` steps, observe none | 355 ms (348 to 358) | 401.5 ms (391 to 408) |
| the same, client's wall time | 360.2 ms | 407.1 ms |
| `GET /v1/screenshot`, client's wall time | 33.4 ms | 34.5 ms (31.1 to 50.7) |
| `frame-cross-origin.html`, click "부모 버튼" (top page) | 314 ms | 361 ms |
| the same page, click "프레임 X1 버튼" (cross-site frame) | 329 ms (323 to 334) | 378 ms (355 to 385) |

With the trace off M2 costs nothing that shows (guard, gate and events are in both
columns). The trace costs about 45 ms per `act`, all of it the wait for the "before"
picture; the "after" picture is not waited for. A click into a cross-site frame costs
about 15 ms more than one on the top page (more round trips for the frame, and the wait of
decision 18); M1 has no number for it. No load test was run.

A cheaper "before" picture is possible in two ways that were not built: the X screen read
from Xvnc (no call into the page at all, shows the address bar too, needs a JPEG encoder),
or a screencast whose last frame is kept (no wait, costs encoding whenever the page draws).

## Gates (final tree, `CARGO_TARGET_DIR=target/control`)

- `cargo fmt --all --check`, `taplo fmt --check`: clean.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo test --workspace --no-fail-fast`: 429 passed, 0 failed (nb-api 44, nb-driver 114,
  nb-daemon 90; the 101 ignored are the end-to-end cases).
- nb-daemon's suite 20 times in a loop: 20 of 20 with 90 passed. The serve test that was
  flaky after R1 did not fail in these or in the 20 runs before the last changes.
- `cargo deny check`: advisories, bans, licenses, sources ok.
- `dev/build.sh` and `dev/build.sh --amd64`: built.
- `dev/e2e.sh` itself was not run (it is the harness builder's and builds its own image);
  its cases were run against my container, see above.

### After the real-site fixes (the fourth follow-up, 10:57, read in the state file first)

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features --
  -D warnings`: clean but for `crates/nb-guard/tests/r2_probe.rs`, a file that appeared at
  11:15 and is not mine (two `unwrap`s, one line to format). Clippy without nb-guard's
  tests is clean. `taplo fmt --check`: clean. `shellcheck dev/*.sh`: clean.
- `cargo test --workspace --no-fail-fast`: 460 passed, 0 failed, 112 ignored (nb-driver
  119, nb-daemon 90, nb-api 44). nb-driver's suite 20 times: 20 of 20 with 119 passed.
- `cargo deny check`: ok. `dev/build.sh` and `--amd64`: built (nodeul-browserd 4,535,280
  bytes for aarch64, 5,217,488 for x86_64).
- The e2e cases as they were in the tree at 11:17 (103, the harness is adding to them),
  against my container (`:realsite` with this tree's daemon, policy `ask`, trace on;
  `real/e2e.after.out`): 99 pass, 4 fail, none through the driver: the two known ones
  (`api::a_download_is_an_event_not_a_navigation`,
  `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed`: the guard asks), and
  the two new live cases (`live::a_controller_clicks_and_types_…`,
  `live::the_clipboard_goes_in_and_never_out`), which need the Openbox fix that the
  `:realsite` image does not have. `dev/e2e.sh` itself was not run.

The coordinator's first three follow-ups (labels 09:35, 10:15, 10:35) were each read in
`coordinator-state.md` before I acted on them.

One thing I did that I should not have: a command of mine began with `git checkout --`
(no path). The repository has no commit and no tracked file, so it changed nothing (checked:
`git status` as before, my edits in place), but it is a git command that can change things.

## R2 fixes

Round of 2026-12-04, 11:30 to 13:15. Stopped at the coordinator's handoff of 13:06 (read in
`coordinator-state.md` first, as were the messages of 11:55, 11:59, 12:31 and 12:52). This
section is the account of every item given to the control builder (D): where it stands, how
it was proved, where its code is, and what the next person has to know.

Counts: **44 items; 40 done, 3 half done (G9, B2, B3), 1 not started (B4).** "Done" means
the code is in the tree with a test that fails without it or a proof on Chromium, as the row
says. What was not run on Chromium is listed under "Not verified"; many rows are done by
tests alone.

State of the tree at the stop (run on the checkout itself, `CARGO_TARGET_DIR=target/control`,
13:13): `cargo fmt --all --check` clean; `cargo check --workspace --all-targets` passes;
`cargo test -p nb-driver -p nb-daemon -p nb-api` passes (163, 108, 48);
`cargo clippy --workspace --all-targets --all-features -- -D warnings` clean. Not run on the
final tree: `cargo test --workspace`, `taplo fmt --check`, `cargo deny check`,
`dev/build.sh`, `dev/build.sh --amd64`, `dev/e2e.sh`, the click and fill measurements.

**The release binaries in `target/control/aarch64-unknown-linux-musl/release/` are older
than the tree** (built 12:48): they have everything up to and including J and the label fix
of row G2, and nothing of the reader's blockers B1 to B3. Every Chromium proof below was made
with those binaries or the build before them (12:12), on the image
`localhost/nodeul-browser:realsite` with `openbox.fixed.xml`. B1, B2 and B3 have never run
in a browser.

### The items

Proof words: "test" is a unit or HTTP test in the named file that fails without the fix
("mutated" where that was checked by taking the fix out); "Chromium" is a run against the
container, scripts in the scratch directory (`g1.py` to `g5.py`, `real/j1.py` to `j3.py`).

Control findings (`r2-findings-control.md`):

| # | item | state | proof | code |
|---|---|---|---|---|
| C1 | major: nothing from a person's time reaches a result | done | tests `nothing_of_a_person_s_time_reaches_the_result_of_the_act_that_ran`, `a_person_who_takes_the_browser_ends_the_batch_and_is_not_shown`, `what_was_read_while_a_person_took_the_browser_is_not_returned` (steps.rs, mutated); Chromium `g4.py major1`: `wait 2500` ended 0.41 s into the call at the take, the popup the person opened is a second tab and no event, no console line or title of theirs in either result | driver `lib.rs` `enter`, `person_since`, `hear_of_a_person`; `wait.rs` `Cancel::person_since`; `act.rs` `taken`, `still_ours`, `last_look`; daemon `rules.rs` `people`, `on_change`; `control.rs` `people` counter and `wakes` |
| C2 | major: a call that spans a take and release during a waiting `request_help` is told | done | test `what_was_read_across_a_person_s_time_is_not_returned_whoever_was_told` (steps.rs, mutated). Chromium `g4.py major2` shows less than the finding: an `act` that runs when `request_help` arrives ends at once (the state left AGENT), so it cannot span; a snapshot that spans cannot be timed from outside | the same |
| C3 | major: `type` stops at a take | done | test `input_stops_the_moment_a_person_takes_the_browser` (mutated); Chromium `g4.py major3`: 185 of 3,960 ASCII characters in the field at the take, 185 half a second later, call answered 0.45 s in | `steps.rs` `type_text` (asks before every unit), `act.rs` `still_ours` in `mouse`, `key`, `insert`, `guard` |
| C4 | refusals at once, not behind the running call | done | test `a_refusal_does_not_wait_for_the_call_that_runs`; Chromium `g4.py minors`: `human_in_control` after 1 ms | daemon `http/tools.rs` `journaled` (admit before the turn) |
| C5 | refused calls not journaled | done | tests `a_call_the_agent_may_not_make_is_not_journaled` (calls.rs, mutated), `a_call_refused_while_a_person_is_in_the_way_runs_when_it_comes_again` (http/tests.rs); Chromium: the same `call_id` ran after the release | `calls.rs` `begin(.., admit)`, `Begin::Refused` |
| C6 | a retried `request_help` joins the wait | done | tests `a_call_with_a_grace_waits_that_long_for_its_client_to_come_again` (mutated), `a_retried_request_for_help_joins_the_one_that_waits`; Chromium `g4.py help`: state still `help_requested` 1.5 s after the client hung up, one `help_requested` event, the retry got `handed_back` | `calls.rs` grace in `Outcome::drop`, `cancel_if_still_left`; `http/help.rs` `RETRY_GRACE` 30 s |
| C7 | the `[control]` line on a failed step | done | test `a_person_who_comes_after_a_failed_step_is_said_in_the_result` | `act.rs` |
| C8 | an event when help is withdrawn | done | test `a_cancelled_help_request_is_withdrawn_and_a_person_keeps_what_they_took` (control.rs); Chromium: `control_changed` `human` to `human`, reason `help_withdrawn` | `control.rs` `withdraw` |
| C10 | `ControlAction` removed | done | it is gone from nb-api and nothing in the workspace named it | `nb-api/src/control.rs` |

C9 is the live fixer's. Live finding 9 (input around take and release), left with D by the
live fixer: done as a 200 ms wait before the first call after a hand-back that just happened;
test `the_first_call_after_a_hand_back_lets_the_last_input_land` (mutated); `wait.rs`
`input_tail`, used in `lib.rs` `enter`. Counted below as L9.

Wiring findings (`r2-findings-wiring.md`):

| # | item | state | proof | code |
|---|---|---|---|---|
| W1 | no click after a dialog on mousedown, whichever answer | done | test `a_press_a_dialog_opens_on_is_released_when_the_dialog_has_closed`; Chromium `g3.py mousedown` through `act` on `r1/dialog-mousedown.html`: 누름 1, 뗌 1, 클릭 0 after accept and after dismiss, no button left down, the next click works | `element.rs` `released` |
| W2 | no trace picture between a hand-back and the next new document, none on strict origins; the record says why | done | tests `no_picture_is_kept_of_what_a_person_may_have_typed`, `no_picture_is_taken_while_a_person_has_the_browser` (steps.rs); the reasons in the record are asserted in trace.rs (`over_its_size_the_trace_gives_up_its_oldest_hour`, `a_slow_picture_holds_up_only_its_own_record`). Not run on Chromium | driver `picture.rs`, `model.rs` `person_typed`, `Policy::no_pictures_of`; daemon `rules.rs` `no_pictures_of`, `http/tools.rs` and `trace.rs` `screenshots_skipped` |
| W3 | records bounded and counted in the cap | done | tests `a_record_is_one_bounded_line`, `over_its_size_the_trace_gives_up_its_oldest_hour` (trace.rs) | `trace.rs` (`HOUR_ALLOWANCE`) |
| W5 | the before picture: reuse, after the tab is in front, wait only when needed | done | tests `the_picture_an_act_left_is_the_next_act_s_picture_before`, `the_picture_before_an_act_is_there_before_its_first_step`. Not measured again | `act.rs` `picture_at_the_end`, `model.rs` `State::left` |
| W6 | a picture that never comes holds up only its own record | done | test `a_slow_picture_holds_up_only_its_own_record` (trace.rs) | `trace.rs` |
| W8 | `preflight` can be cancelled and hears of shutdown | done | test `a_preflight_that_waits_is_cancelled_and_told_of_the_stop` (http/tests.rs, mutated) | `http/review.rs` (the call is listed under its `call_id`) |

Guard rows of owner D (`r2-fix-plan.md`); the driver gives the facts, G's rules judge them:

| # | item | state | proof | code |
|---|---|---|---|---|
| G1 | the focused element named as refs are | done | test `the_guard_gets_live_facts_and_every_enter`; Chromium `g1.py`: Enter and Space on a focused `<input type=submit value="12,000원 결제">` are payment by the target's name, Enter on a focused button that holds only a picture with `alt` too | `element.rs` `focused`, `seen` |
| G2 | values of the form in the facts; preflight gives no approval id after a fill of the same call | done | tests `a_planned_act_is_read_for_the_guard_without_touching_the_page`, `the_guard_gets_live_facts_and_every_enter`; Chromium: the `[approval]` line lists `"받는 분"="홍길동", "카드 비밀번호"="<hidden>", "요청 사항"=…, "결제 수단"=…`. Found there and fixed at 12:45: a field inside its `<label>` was named with the label's whole text, the textarea's text and the select's options included | `page.js` `valuesOf`, `fieldName`, `labelOf`; `plan.rs`; `rules.rs` `asked` |
| G3 | the modal's question | done | Chromium `g2.py`: `확인` in the modal is payment because of "결제하시겠습니까" in the question, facts carry `question` and `context`; no unit test can reach `page.js` | `page.js` `questionOf` |
| G6 | Control+Enter and Meta+Enter in a field | done | test `the_guard_hears_the_key_and_what_is_held_with_it`; Chromium `g3.py key`: stopped with `approval_required`, ran with the token, the page said "Control+Enter로 보냄"; plain Enter in the textarea is allowed | `act.rs` `action_of`, `steps.rs` `press` |
| G7 | a dialog's approval bound to the step that opened it | done | test `a_dialog_is_answered_for_the_element_whose_step_opened_it`; Chromium `g3.py dialog`: the `dialog accept` step has target `button "12화 열기"` and the message as context | `model.rs` `Opener`, `steps.rs` `answer` |
| G8 | the guard judges the element whose activation runs | done | test `the_guard_judges_the_element_a_press_works`. On Chromium only the plain case ran (a ref on the button itself); the outline gives no ref inside a button, so a hit on an inner node could not be made from outside | `page.js` `activated`, `acts`, `reaches`; `steps.rs` `judged_at` |
| G9 | every frame up to the top, the frame of a dialog, the opener of a blank page | **half** | the frames of a target are done: test `the_guard_is_told_every_frame_around_the_target`; Chromium `g5.py` on the new `r2/guard-frame.html` (the frame is another process): `frames: ["http://localhost:18080"]`, the line says "in a frame of http://localhost:18080". Remains: the code for the opener of an `about:blank` or `blob:` page (`Tab::opener_origin`) and for a dialog raised inside a frame is there, and no driver test makes either case (the tests assert the empty answer of a top document; `rules.rs` and nb-api only pass a given value on); neither ran on Chromium | `model.rs` `frames_around`, `opener_origin`, `OpenedIn` |
| G10 | `reload` of a page that came from a sent form is refused | done | test `a_page_that_came_from_a_sent_form_is_not_reloaded`; Chromium `g3.py post`: `denied_by_policy`, the text names `goto` and the address; `back` then `reload` works | `model.rs` `posted`, `steps.rs` `reload` |
| G13 | the target looked at again right before the input | done | tests `a_click_does_not_go_to_what_the_page_put_under_the_point_since`, `a_key_does_not_go_to_what_took_the_focus_since`. Not run on Chromium | `steps.rs` `judged_at`, `element.rs` `still_focused` |
| G17 | where the act goes is shown | done | nb-api test `a_guarded_step_shows_where_it_goes_and_what_it_sends`; Chromium: "sends to http://127.0.0.1:18080/echo" on the line. The `href` of a link was not seen on Chromium (G's rules allowed the link of the fixture) | `nb-api/src/control.rs` `BoundFacts`; `rules.rs` |
| G20 | no guard work on steps that cannot be guarded | done | test `the_page_gathers_the_guard_s_facts_only_for_steps_judged_by_words`. The click and the fill batch were not measured again | `page.js` `wordsOf(el, judged)`, `factsOf` |
| G21 | focus inside a frame the driver has no session for | done | test `no_key_goes_into_a_frame_the_driver_cannot_see_into` (the key is refused with `timeout`). On Chromium the case itself could not be made (the driver attaches at once); what ran is the other side: a focus inside a frame of another process is followed and named (`g5.py`) | `element.rs` `focus_node` |

From real pages (`real-sites.md`):

| # | item | state | proof | code |
|---|---|---|---|---|
| J | `fill` ok and the page never sees the text (Yes24) | done | cause below; test `text_goes_in_between_the_press_and_the_release_of_a_key`; Chromium on the new `r2/fill-keys.html` (both `fill` + Enter and `fill` + click: "검색 결과: 소년이 온다"); Yes24 itself: `fill` + `press Enter` went to the search results (3 loads of the site in all) | `element.rs` `insert`, `commit`; `keys.rs` `COMPOSING` |
| T1 | a click renames the search box and the next fill of the batch is `stale_ref` | done | test `a_field_a_step_of_the_call_renamed_is_still_the_field`. Not run on Naver Map | `element.rs` `is_the_field_renamed`, `has_found` |
| T4 | `until` watches the first tab after a click opened a popup | done | test `until_also_looks_in_the_tab_the_call_opened`. Not run on Kakao Map | `steps.rs` `popup`, `act.rs` `waited_for`; wire: `UntilOutcome.tab` |
| DC | targets with `display: contents` | done | test `an_element_of_no_size_is_clicked_at_what_it_shows`; Chromium `g1.py`: `click` on the `display: contents` button of `r2/guard-facts.html` ran its handler | `element.rs` `part`, `page.js` |

The coordinator's additions of 11:55 and 11:59:

| # | item | state | proof | code |
|---|---|---|---|---|
| A1 | no `Debug` of a type that holds a token prints it | done | nb-api test `no_debug_output_prints_a_token`; `StepSite` in the driver writes `approval` as not shown | `nb-api/src/control.rs`, `tools/act.rs`, `text.rs` `NotShown`; `nb-driver/src/policy.rs` |
| A2 | `GET /v1/approvals` | done | test `the_approvals_that_wait_are_listed_and_approved` (http/tests.rs): the list with its facts, `approved` turns true, a second approval of the same id gives a second token. Not run on Chromium | `http/review.rs` `waiting`; nb-api `WaitingApprovals` |
| A3 | a take that names a live token id nobody holds: 400 | done | test `a_take_names_only_a_live_token_that_can_type` (unknown id and a viewer's id). Not run on Chromium | `http/control.rs` `holder` |
| A4 | `Throttled` answers 429 `busy` | done | the same approvals test (the 17th ask of a minute) | `http/review.rs`, `http/control.rs` `refused` |

The four items from the live fixer (12:31):

| # | item | state | proof | code |
|---|---|---|---|---|
| L1 | `DELETE /v1/live-tokens/{id}`, control handed back when the revoked token holds it | done | tests `revoking_the_live_token_that_holds_the_browser_hands_it_back` (http/tests.rs), `a_holder_whose_link_is_revoked_loses_the_browser` (control.rs). Not run on Chromium | `http/control.rs` `revoke_live_token`; `control.rs` `revoked` |
| L2 | 400 when `info(id)` finds nothing or the id is a viewer's | done | as A3 | `http/control.rs` `holder` |
| L3 | a `busy` code for the agent scope's 503 and the approvals throttle | done | nb-api `every_code_has_its_wire_name_and_one_sentence`; the test in `http/access.rs` asserts `busy` | `nb-api/src/error.rs`; two lines in L's `http/access.rs` (L's notes allowed it) |
| L4 | the holder's link expired and its last connection closed: control goes back, ended `left` | done | test `a_holder_whose_link_has_expired_and_who_is_gone_loses_the_browser` (mutated). Not run on Chromium with a real WebSocket | `control.rs` `connection_opened`, `connection_closed`, `idle_check`; two lines in L's `gate.rs` (`opened`, `closed`) |
| L9 | live finding 9, see above | done | test | `wait.rs` `input_tail` |

The four blockers from the reading-side fixer (12:52):

| # | item | state | proof | code |
|---|---|---|---|---|
| B1 | `stale_ref` on every element whose name got a gap | done | tests `a_ref_whose_name_the_outline_drew_apart_is_acted_on` (steps.rs, on the recorded page `real-joined-names`; fails for each of the two comparisons when it is put back) and `a_name_is_the_same_with_or_without_the_gaps_the_outline_writes` (element.rs). **Not run on Chromium**, not on Naver Map | `element.rs` `same_name`, `letters`, used in `Seen::renamed` and where `element.named` is kept; `snapshot.rs` `BOUND_NAME_CHARS` is now `pub(crate)` |
| B2 | H: a route change counts as activity; "no change seen yet" | **half**: done by tests, never run in a browser | tests `a_new_address_within_the_document_holds_the_wait_for_what_it_draws`, `what_the_browser_does_about_input_is_not_the_page_s_answer` (settle.rs, both mutated), `a_step_the_page_showed_no_answer_to_says_so_on_its_line` (steps.rs), nb-api `reports_a_step_the_page_showed_no_answer_to`. `page.js` changed for it (see the trap below) and only its syntax was checked. `real/late-route.html` was not run | `model.rs` (`stir` on `Page.navigatedWithinDocument`, `Tab::changes`, `feedback`, `REPORT_FEEDBACK`, `State::noted`); `settle.rs` `Settled::answered`; `act.rs` `Expect::Answer` in `finish`; nb-api `Receipt::NoChange`; `page.js` `feedback` |
| B3 | N: the status of the main document in the challenge test; `bot_check` | **half** | done by tests: `a_challenge_is_known_by_how_the_server_answered` (mutated), `nothing_is_put_into_a_bot_check` (steps.rs); nb-api: the code and its sentence. What remains is listed below | `tree.rs` `Answered`, `CHALLENGE_HEADER`, `build(.., answered)`; `model.rs` `Got`, `DocumentAnswer`, `Tab::answer`, `Tab::check_known`, `BotCheck`; `capture.rs` `Plan::answered`; `steps.rs` `no_bot_check`, called in `act.rs` `step`; `nb-api/src/error.rs` `BotCheck` |
| B4 | a click scrolls an `overflow: hidden` box and leaves it scrolled | **not started** | only read: `element.rs` `point` (two rounds: `show`, then the helper `center`), `page.js` line 665 (`scrollIntoView({block: 'center', inline: 'center'})`). Nothing was changed | |

What remains of B2: a run in a browser. The Rust side has its tests; the change in
`page.js` (which events count as the page's answer) can only be proved there, on
`real/late-route.html` and on an ordinary click, and has not been.

What remains of B3:

- Only one marker goes with the status: 403, 429 or 503 together with the header
  `cf-mitigated: challenge` is "Cloudflare". The ruling says "together with a marker"; the
  words of a block page (`Mark::Text`) still need a short page whatever the status. Whether
  a refusal status should lift the short-page test is open.
- `hover` and `scroll` are not refused (they put nothing into the page); `click`, `fill`,
  `type`, `press`, `select` and `check` are. The ruling names press, type, fill and click.
- The refusal is not in `preflight` and not in the `upload` tool.
- The step reads the page for the question only when the model does not know: for a document
  no call has captured, and for a page that holds the frame of a check (by its address) and
  changed since its last capture. A page without such a frame that was no check when it was
  last captured is taken as none after it changes: a block text that a script writes into
  the same document later is not seen until the next snapshot. Written as a limit; the other
  choice costs a capture before every input step.
- Not in a browser, and no fixture or e2e case was added for the status (the fixture server
  would have to answer 403 with the header). `docs/design.md` and the tool descriptions do
  not know the code.

### Causes found, and traps

- **J.** Yes24's search box runs `init_searchbox()` on `keydown` and `mousedown`: it clears
  the advertisement keyword (`input#keywordAd`) and on its first call the box and its ad
  class. `fill` sent `Input.insertText` and no key, so the ad state stayed and the Enter
  that followed cleared the text and searched the ad. Text now goes in the way an input
  method or a phone keyboard sends it: `rawKeyDown` with key `Process` (229, no code),
  composition and `insertText`, `keyUp`. One pair around the whole text of a `fill` and
  around every run of non-ASCII text of a `type`, not one per character. `Recorded::typed()`
  in the test kit leaves the `Process` key out.
- **B1.** `Seen` (the browser's own name of the node, from `Accessibility.getPartialAXTree`)
  has no gaps; the outline's `Node.name` has them since the reader's `spaced`. White space
  and `·` are left out of both sides before comparing; a bound name of 500 characters (the
  cut) only has to be the beginning of the other. The test kit answers
  `getPartialAXTree` from the recording by itself (`testkit.rs`, before `shows`), so a
  recorded page does show this fault; the reader's note that it cannot is not so.
- **B2, a trap in `page.js`.** The observer reported `focusin`, `focusout`, `transitionend`
  and `animationend` as DOM changes, so nearly every click "changed" the page. They now
  report bit 4: they still hold the wait (`Tab::stirs`) and still age a capture
  (`stamp.dom`), and they do not count as the page's answer (`Tab::changes`). A click on a
  field that takes text, or on a native select, and every key but Enter never get the "no
  change seen yet" line; `type` never does. In the middle of a batch the line comes after
  the 50 ms look, which is by design the only wait there. The ruling's fixture
  (`real/late-route.html`, change 320 ms after the click) should give the line and the old
  page; nothing reads the page a second time.
- **C3.** A run of non-ASCII text is one browser command: it cannot be stopped half way. A
  take stops typing between units (one unit per ASCII character, per Enter, per run).
- **C2.** A running `act` ends when the agent's own `request_help` arrives, because the
  state leaves AGENT. This is the old rule for a take, reached by another road; nobody
  ruled on it.
- **Wakes.** `Control::on_change` wakes run under the control lock and must not call back
  into `Control`. The people counter is raised after the state is swapped; `admit` and the
  gate stay atomic reads.
- **The help flow hung once in my script**, not in the daemon: the script sent
  `POST /v1/cancel` with the agent token on TCP (403) and then waited for the help call.
  With the control token it runs (C6, C8 above).
- **Call ids are remembered.** A script that uses a fixed `call_id` twice gets the journal's
  answer the second time, also for `request_help`.
- **Tests of `tree::build`** go through the recorded pages; its new third argument is
  `Answered::default()` for a page that came without an answer.
- G's rules, seen while proving and not mine: `link "구매하기"` and
  `button "12화 구매 300코인"` are `allowed` on a page that is no checkout (the order words
  need a price in won or a checkout page).

### What changed on the wire

- `act` results: `UntilOutcome.tab`; a `[stopped]` line when a person came; receipts
  `approved` and the new `{"type": "no_change"}` ("no change seen yet"); the longer
  `[approval]` line (frames, where it sends, the values, the question).
- `GuardedStep`: `question`, `option`, `href`, `frames`, `opener_origin`, `form.values`
  (flattened `BoundFacts`); `PreflightVerdict::Unknown` for a guarded step after a fill of
  the same call.
- Errors: new codes `busy` (HTTP 503 on the agent scope with `Retry-After: 1`, HTTP 429 for
  the approvals throttle) and `bot_check` (a tool result, HTTP 200). `reload` after a sent
  form: `denied_by_policy`. A key or click whose target changed since the guard was asked:
  `page_changed`. A key with the focus in a frame the driver cannot see: `timeout`.
- Routes: `GET /v1/approvals` (control) gives
  `{approvals: [{…facts, asked_at_ms, expires_at_ms, approved}]}`;
  `DELETE /v1/live-tokens/{id}` (control) gives the `StateResponse`, 404 `invalid_argument`
  for an id not held, 400 for what is no number; `POST /v1/control/take` with `live_token`:
  400 for an unknown id and for a viewer's. An approved, unused approval id can be approved
  again (a second token).
- Bounds: `caller` at most 128 characters, `approved_by` trimmed and at most 80.
- Control: `ControlAction` is gone; reasons `left` and `revoked` in `control_changed` and in
  `last_human.ended`; `control_changed` with `from` equal to `to` and reason
  `help_withdrawn` when help is withdrawn after a take; a `request_help` that waited gets
  `left_idle` for both new endings.
- Journal: a refused new call is not journaled; a `request_help` whose client hung up waits
  30 s for the same `call_id` before it is withdrawn; a `preflight` is listed under its
  `call_id` and ends with 503 `cancelled` on `POST /v1/cancel` and at shutdown.
- Trace: `TraceRecord.screenshots_skipped` with the reason per picture; a record is one
  bounded line and counts in the cap.
- Input: one `Process` key pair around filled and typed text; 200 ms before the first call
  after a hand-back that just happened.

### What the harness has to add to e2e, and the CLI

- New pages: `fixtures/r2/fill-keys.html` (J), `r2/guard-facts.html` (rows G1 to G10 and
  `display: contents`), `r2/guard-frame.html` (G9, G21; it loads the facts page from the
  other loopback name of the same port, so the daemon needs loopback allowed). The scripts
  `g1.py` to `g5.py` in the scratch directory are the cases, written against these pages.
- Cases: a take during `act [click, wait]` (C1), during a long ASCII `type` (C3); a refused
  call under the same `call_id` after the release (C5); `request_help` retried within the
  grace (C6); the `help_withdrawn` event after a take (C8); dialog on mousedown, both
  answers, the click approved first because the fixture's button is destructive (W1); the
  trace record after a hand-back (W2); the approved Control+Enter; POST then `reload`;
  `GET /v1/approvals`; `DELETE /v1/live-tokens/{id}` while that token holds the browser; a
  controller link that expires with its socket closed (L4); `click` on the first button of
  `real/joined-names.html` (B1); the line on `real/late-route.html` (B2); a page answered
  403 with `cf-mitigated: challenge` and a `press` on it (B3).
- CLI and MCP: `live-token revoke`, listing the approvals that wait, the two new error
  codes, the `no_change` receipt in the text of a step.

### Not verified

- Nothing of B1, B2, B3 in a browser; no real site for T1 (Naver Map) and T4 (Kakao Map).
- Not on Chromium: W2, W3, W5, W6, W8, G13, the inner-node case of G8, the link address of
  G17, the blank-page opener of G9, A2, A3, A4, L1, L2, L4.
- The measurements of a click and of the 8-step fill batch, trace on and off, were not made
  again. Since the last numbers (trace on: click 361.5 ms, batch 404 ms; off: 315 and 355)
  the batch sends two more key events per `fill`, and every input step takes the model's
  lock once more for the bot check.
- `cargo test --workspace`, `taplo`, `cargo deny`, both image builds and `dev/e2e.sh` on the
  final tree. The existing e2e cases were not run against this tree.
- Whether `nb-cli` and `nb-e2e` handle the new receipt, codes and reasons beyond compiling.
- `docs/design.md`, `fixtures/README.md` and the tool descriptions were not touched; they do
  not have the new routes, codes, receipt and reasons.

### Decisions of this round

1. Withdrawn help after a take is a `control_changed` with `from` equal to `to`, not a new
   event type: `nb-cli` matches `DaemonEvent` exhaustively.
2. A holder whose link expires while it has no connection open loses the browser at the
   expiry, not only at the close of a connection.
3. The retry grace of `request_help` is 30 s and begins again each time the last waiter
   leaves.
4. A refused new call is not journaled; a known call keeps its answer.
5. `DELETE /v1/live-tokens/{id}` answers 200 with the state; 404 for an id not held.
6. `approved_by` is trimmed and at most 80 characters; `caller` at most 128.
7. The agent scope's busy answer stays HTTP 503; only the approvals throttle is 429.
8. Text goes in under one `Process` key pair, not one per character.
9. The input tail is 200 ms and only after a hand-back that just happened.
10. Limit: one browser command already sent can land after a take, and one WebSocket
    message of a person's input after a release.
11. "No change seen yet" is said for a click on what takes no text and is no select, and
    for Enter; a moved focus and a finished style are not a change.
12. The bot check refusal covers `click`, `fill`, `type`, `press`, `select`, `check`; see
    "What remains of B3" for how the page is known.

### Left in place

- Scratch directory `/private/tmp/claude-501/s/554881358648/scratchpad/control/`: the
  scripts named above, `mirror.sh` (a copy of the checkout to build in), `mmutate.py` (takes
  one fix out, runs a test, puts it back), `fmt.sh`, `rel.sh`, `ctl.sh`. No token file is
  left there.
- The container `nodeul-browser-ctl`, its volume and its secrets are removed. The image
  `localhost/nodeul-browser:realsite` was not touched.
