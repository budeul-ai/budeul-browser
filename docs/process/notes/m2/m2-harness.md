# M2 harness side: report (harness implementer)

Owner of `crates/nb-cli/`, `crates/nb-e2e/`, `crates/nb-fixture/`, `fixtures/` (D and G may
add pages under `fixtures/real/` and `fixtures/r2/`), `dev/`, `image/openbox.xml`,
`image/Containerfile`, `AGENTS.md`. Part 2 of the handoff of 10:56 in `coordinator-state.md`
(CLI, MCP, e2e for M2, the openbox fix, `dev/build.sh`). Written 2026-12-04, before the R2
fix round's changes (11:26) reached anything tested here: everything below was built and run
against the M2 tree as of 10:31 (the snapshot `scratchpad/m2base`, nb-driver of 10:31, my
paths laid over it), image `localhost/nodeul-browser:harness` (fab0c5a3b5e5, arm64), never
against `:realsite` except for one negative control (below). Part 3 (e2e for the R2 fixes,
the live view, the browser's policy, the real-site pages, finding Q) ran against the live
checkout: see "Part 3" below, which supersedes "Status" for the tree of 13:43.

The plan this replaces (questions to D, H, G, the planned case list) is kept in my scratchpad
as `m2-harness.plan.md` (not durable); where the build differs from it, "Decisions" says so.

## Status

Done, all green on `:harness` (logs under `scratchpad/h2/`):

- The whole suite twice (`dev/e2e.sh --no-build`, both phases, port 17318): run 1
  131 of 131 (121 main, 4 restart, 6 settings; the `cli` case did not exist yet,
  `full1.log`), run 2 132 of 132 (122, 4, 6; `full2.log`). After the last edits (token-safe
  refusals, below) the cases they touch ran once more: approvals 5, cli 1, restart 1, pass
  (`after-safety.log`).
- `dev/smoke.sh --no-build` on 17319 (`nodeul-browser-smoke-h`): all checks passed
  (`smoke.log`).
- In the snapshot: `cargo clippy --workspace --all-targets -- -D warnings` clean;
  `cargo test --workspace` 446 passed, 132 ignored (the e2e cases); rustfmt on my files,
  taplo on my manifests, shellcheck on `dev/*.sh` clean.
- Not run against the live checkout, where nb-guard, nb-live, nb-daemon and nb-driver change
  in the R2 fix round since 11:26. My files in the checkout equal those in the snapshot;
  only pages the reader fixer added under `fixtures/real/` after my last sync differ.
- My containers, volumes and secrets (`nodeul-browser-e2e-h`, `nodeul-browser-smoke-h`) are
  gone; the image tag `:harness` stays for part 3.

## Part 3 (R2 fixes, the live view, the policy, the real-site pages)

Parts 3a (handoff of 13:06) and 3b (section "13:14 — D stopped (the tree compiles)" of
`coordinator-state.md`). Built and run against the live checkout, not a snapshot: the final
run is on the tree as of 13:43 (image `:harness` 95b0b3a93d75, arm64; the closer's last
change before it, `nb-driver/src/element.rs` and `steps.rs`, is of 13:41; its
`fixtures/r2/guard-inner.html` of 13:52 came after and is in no run of mine).

### Final run (tree of 13:43, image `:harness` 95b0b3a93d75)

Logs in `scratchpad/`: `e2e-final.log`, `e2e-hover-1.log`, `e2e-hover-2.log`,
`smoke-final.log`, `smoke-final2.log`.

- `dev/e2e.sh --no-build`, all phases (13:44 to 13:55): main **152 of 153**, restart **4 of
  4**, settings **6 of 6**: 162 of 163.
- The one failure, `selects::hover_opens_a_menu_whose_links_then_appear` (an old case, not
  touched in part 3), is the product's and intermittent: alone it then passed once and failed
  once. It passed in every run before, the last at 13:27 on the image of 13:16 (923be3e38ee5,
  now `:closer`); the image of this run has the closer's `nb-driver/src/page.js` of 13:38
  (bringing an element into view by hand instead of `scrollIntoView`, finding B4) and
  `element.rs`, `steps.rs` of 13:41. Output:

  ```
  expected ok, got Some(ApiError { code: NotVisible, message: "e11296 (link \"가전\") has no area to click" }):
  [act] stopped at step 1 of 1 · 53 ms
  1 click e11296 failed: not_visible: e11296 (link "가전") has no area to click. ...
  [view] 0-713 of 895 px · snapshot s1038 · control: agent
    - status "카테고리 메뉴가 닫혔습니다"
      - navigation "카테고리 메뉴" [ref=e11294]
        - button "카테고리" [ref=e11295] collapsed
  [below] 182 px more
  ```

  As I read it: the hover left the pointer on the menu at the bottom of the view; the click
  scrolls the page to bring "가전" (below the view) in, the menu moves out from under the
  pointer, Chromium sends `mouseleave`, the page closes the menu (status "닫혔습니다"), and
  the link has no box left; the step then restores the scroll (the view is back at 0). With
  `scrollIntoView` the same scroll happened but the click evidently came before the
  `mouseleave`. Not proved: only the timing differs between the passing and failing runs.
- `dev/smoke.sh --no-build` on 17319: first run 55 of 56, the new check "no extension can be
  installed by policy" failed on my pattern (Chromium prints the value as `["*"]`, not `*`);
  fixed in `dev/smoke.sh`, second run **all 56 checks passed**.
- Gates on my crates: `cargo clippy -p nb-cli -p nb-e2e -p nb-fixture --all-targets
  --all-features -- -D warnings` clean; `cargo test -p nb-cli -p nb-e2e -p nb-fixture` all
  pass (the 163 e2e cases ignored there); rustfmt on my files, `taplo fmt --check`,
  `shellcheck dev/*.sh` clean.
- My containers, volumes and secrets are gone. The tag `:harness` then named 95b0b3a93d75;
  the coordinator removed it at 15:09 (the gated image is `:dev` = `:m2`).

### What part 3 changed (my files only)

- `crates/nb-e2e/tests/e2e/`: new modules `guard.rs` (8 cases), `policy.rs` (2), `real.rs`
  (12); new cases in `control.rs` (4), `help.rs` (1), `http.rs` (1), `live.rs` (3, and the
  expiry and relay cases split and extended); rewritten `trace.rs`
  `no_picture_is_taken_while_a_person_has_the_browser` (W2), `dialogs.rs` mousedown (W1, both
  answers), `control.rs` `a_take_stops_a_batch_at_once` (C1), `unnamed.rs` hints as words;
  `cli.rs` now runs `approvals` and `live-token revoke` against the daemon.
- `crates/nb-e2e/src/control.rs`: `waiting()` (`GET /v1/approvals`), `revoke(id)` (`DELETE
  /v1/live-tokens/{id}`).
- `crates/nb-cli`: `approvals` (one line per approval: id, `waiting` or `approved, token not
  used yet`, asked, waits until, the guarded step's line); `live-token revoke ID` (DELETE, then
  the state as `state` prints it; `--label`, `--ttl`, `--out` with it are usage errors, exit
  2; an id nobody holds exits 1); `client.rs` `delete`. Finding Q (3a): `nb_cli::shape`
  checks JSON steps and control bodies against the daemon's types before sending, so an error
  names the step and field, never "line 1 column 108". Tests in `tests/cli.rs`.
- `crates/nb-fixture`: `/challenge?status=403|429|503` (status, `cf-mitigated: challenge`, a
  plain shop page; anything else 400), with a unit test.
- `fixtures/fullscreen.html` (new), `fixtures/index.html` (24 groups), `fixtures/README.md`
  (the endpoint, sections 22 to 24 for `fullscreen.html`, `r2/` and `real/`, the W1 row).
- `dev/smoke.sh`: the policy from the driver's side (below).
- `AGENTS.md`: `approvals`, `live-token revoke`, the shape check, the new e2e modules, the
  smoke's policy checks, the fixture endpoints.

### Cases

R2 item ids are those of `m2-control.md`, "R2 fixes". "pass" is the final run unless it says
otherwise.

| module / case | item | what it checks |
|---|---|---|
| **live** | | |
| `the_live_token_travels_as_a_subprotocol_and_never_in_the_address` | live R2 | the token in `Sec-WebSocket-Protocol` opens RFB; the same token as `?token=` is 401 |
| `each_live_token_has_its_own_cap_and_viewers_leave_a_place_for_a_controller` | live R2 | a viewer token 2 connections, a controller 1 (the next 409); viewers get 7 of 8 places, the 8th is a controller's, a 9th 503; every connection gets the whole screen |
| `live_tokens_expire_and_the_log_keeps_none` | live R2 | a viewer's connections end 1008 at expiry; the holder's connection stays until it hands back; bad bodies refused; no token in the daemon's log |
| `the_relay_closes_on_what_it_does_not_take` | live R2 | the refusal table, extended clipboard flags among them: 1008 with the relay's reason |
| `a_korean_paste_arrives_whole` | live R2 | a Hangul ClientCutText plus Ctrl+V lands whole; nothing goes back to the viewer (Xvnc's capability message is not counted) |
| `the_agent_finds_the_clipboard_empty_after_a_hand_back` | live R2 | what a person put on the clipboard is not pasted by the agent after the release |
| **http** `the_agent_has_16_calls_in_flight_on_tcp_and_the_control_side_still_answers` | L3 | 16 calls in flight on TCP; the 17th 503 `busy`, `Retry-After: 1`; `/healthz` and control `/v1/state` 200 meanwhile; all 16 ok; the next call 200 |
| **control** `a_take_stops_a_batch_at_once` | C1 | a take during `[wait 1500, click, wait]`: `[failed, not_run, not_run]`, step 1 `human_in_control`, answered under 1.4 s |
| `revoking_the_live_token_that_holds_the_browser_hands_it_back` | L1 | DELETE gives the state with control `agent`, `last_human.ended` `revoked`, the event; the RFB connection ends 1008 "the live token was revoked"; the token is 401 to connect and to take; again 404 `invalid_argument`; a non-number 400 |
| `a_take_names_only_a_live_token_that_can_type` | A3, L2 | a take naming a viewer's id or an id nobody holds: 400 `invalid_argument` |
| `a_holder_whose_link_expires_with_no_connection_open_loses_the_browser` | L4 | a controller token of 3 s takes with no connection: events take, then `left` within 2 to 6 s; `last_human` by, `left`; the next result's `[control]` line |
| `a_preflight_that_waits_for_its_turn_can_be_cancelled` | W8 | a preflight behind a running act is answered 503 `cancelled` by `POST /v1/cancel` (not the shutdown half) |
| **help** `a_client_that_hangs_up_withdraws_its_help_request` | C6 | still `help_requested` 2 s after the client hung up; withdrawn between 29 and 35 s with the event; the same call id afterwards is not ok |
| `a_help_request_sent_again_after_a_hang_up_joins_the_one_that_waits` | C6 | the retry under the same call id joins; take, release with a note: `handed_back`, one `help_requested`, no withdrawal |
| **dialogs** `a_dialog_opened_on_mousedown_leaves_no_button_pressed` | W1 | accept and dismiss: 누름 1, 뗌 1, 클릭 0 |
| **trace** `no_picture_is_taken_while_a_person_has_the_browser` | W2 | taken over: before only, after skipped `person_has_browser`; first act after the hand-back: none, both `after_person`; after a goto, the after picture and before `after_person`; the next act both |
| **guard** `an_approval_covers_what_the_form_sends_and_its_page_is_not_sent_again` | G2, G10, G17 | the form's values (a secret as `<hidden>`) and action in the facts; preflight after a fill of the same call gives no id; a changed value `page_changed`; restored values run (POST); reload `denied_by_policy` naming goto and `/echo`; back then reload works |
| `a_focused_control_is_judged_by_the_name_a_ref_would_have` | G1 | Enter and Space on a focused `12,000원 결제` and Enter on a focused `결제하기` are payment |
| `control_enter_in_a_field_is_its_send_button` | G6 | Control+Enter in a text area stops, runs with the token |
| `a_modal_s_question_and_a_dialog_s_opener_are_in_the_facts` | G3, G7 | the modal's question in `bound.question`; `dialog accept` is asked with target "12화 열기", dismiss allowed |
| `the_element_a_press_works_is_judged_and_a_link_shows_where_it_goes` | G8 (inner node), G17 (link) | a download link is asked, `bound.href` is the absolute address and the line says ` · goes to …`; an allowed link binds nothing; a click on the picture that fills a button is judged as (button, 결제하기); a `display: contents` button is clicked |
| `a_step_in_a_frame_of_another_origin_names_the_frame` | G9 (frames) | the form's button inside the other-origin frame: `bound.frames == ["http://localhost:18080"]`, the line says "in a frame of http://localhost:18080" |
| `the_approvals_that_wait_are_listed_and_a_second_approval_replaces_the_first` | A2 | `GET /v1/approvals` lists it unapproved, then approved; a second approval gives another token and the first is refused as replaced; a used one is gone from the list |
| `past_16_new_approvals_a_minute_the_next_is_not_kept` | A4 | the 17th distinct ask in a minute is 429 `busy`; 61 s after the last kept ask one is kept again |
| **policy** `fullscreen_is_never_entered_by_the_agent_or_a_person` | policy | after the agent's click and after a person's click plus F11 through the live view: the page says `들어가지 않음`, no `fullscreenchange`, the page's size unchanged a second later |
| `a_person_who_types_a_file_or_source_address_gets_the_block_page` | policy | `file:///etc/hostname` and `view-source:` typed into the address bar: the tab is `chrome-error://chromewebdata/` with heading "페이지가 차단됨", no hostname, no source; no tab holds those addresses |
| **real** `a_click_reaches_a_link_under_its_own_pseudo_element` | real-site | stretched-link cards are clicked through |
| `the_tiles_of_a_map_make_no_lines_and_its_markers_are_clicked_at_what_they_show` | real-site | no lone `- group` lines; 3 markers, each click says "고른 곳" |
| `what_no_scrolling_shows_is_not_counted_above_the_view` | real-site | skip links are not counted above |
| `names_the_page_draws_in_parts_keep_their_gaps` | real-site | `출발 · 도착` and the other joined names |
| `a_place_panel_reads_its_labels_its_phone_line_and_what_its_buttons_say` | real-site | the phone line, `extract text`, `find` in main and in the frame "장소 정보", the ad item |
| `a_bot_check_or_a_block_page_is_for_a_person` | real-site | ten check pages: the note once; no ref in or under the check frame; title and word pages have no refs and `find` matches nothing |
| `a_page_that_only_mentions_a_check_or_hides_one_carries_no_note` | real-site | the badge page and the about page carry no note |
| `a_closed_select_counts_its_options_and_one_is_chosen_by_its_name` | real-site | `options=30`, `options=27`, no option lines; `extract form` has them; select 카자흐스탄 works |
| `what_buttons_say_is_text_and_a_match_is_placed_under_its_own_heading` | real-site | directions and result list |
| `a_name_written_with_its_gaps_is_still_the_element_s_name` | B1 | each of the 5 buttons of `real/joined-names.html` clicked by its ref says "눌렀습니다" |
| `a_click_the_page_has_not_answered_yet_says_so` | B2 | on `real/late-route.html` the click's receipt is `no_change` and the line "no change seen yet"; then the route, `?directions=transit`, heading 길찾기; an ordinary click has no `no_change` |
| `a_page_the_server_answered_as_a_check_takes_no_input` | B3 | `/challenge` 403, 429 and 503: the Cloudflare note once; `press Enter` and `type` fail `bot_check` and the text names `request_help`; what `preflight` says is printed, not checked |
| **cli** `the_control_commands_work_against_the_daemon` | A2, L1 | adds: `approvals` lists the payment approval as `waiting`, then `approved, token not used yet`, then not at all after the act; `live-token revoke ID` with `--label` exits 2, revokes once (`revoked live token ID`), again exits 1 |

### Smoke, the policy from the driver's side

`dev/smoke.sh` now checks, after the policy rows it already had: `FullscreenAllowed false`,
`ExtensionInstallBlocklist ["*"]`, the two `URLBlocklist`/`URLAllowlist` rows (printed as a note);
`Page.navigate` to `file:///etc/hostname`, `view-source:` of the daemon's `/healthz`,
`chrome://settings`, `chrome://version`, `devtools://devtools/bundled/inspector.html` and
`chrome-untrusted://terminal` each ends in `net::ERR_BLOCKED_BY_ADMINISTRATOR`;
`chrome://policy` still loads; `requestFullscreen` with a user gesture (`Runtime.evaluate`,
`userGesture`) is refused or unanswered after 2 s, and `document.fullscreenElement` stays
empty.

### Behaviour found (expectations corrected, nothing weakened)

- Under `FullscreenAllowed: false`, Debian's Chromium 156 keeps `document.fullscreenEnabled`
  true and never settles the promise of `requestFullscreen()`: no rejection, no
  `fullscreenchange`, nothing entered. The page and the case say "들어가지 않음" after 2 s
  without an answer; a late `들어감` would still fail the case. F11 through the live view
  changes nothing.
- A blocked address a person types shows the block page under `chrome-error://chromewebdata/`
  with the heading "페이지가 차단됨"; the tab list never holds the typed address.
- Xvnc sends its extended clipboard capabilities (flag `0x1f000001`, the caps bit with the
  notify and provide bits as capabilities) to every client; it is no paste going back.
- The guard binds `href` only for a step it asks about or denies; a link to the page where
  something is bought (`구매하기` to `?paid=1`) is allowed by the rule (`Links::Never`) and
  binds nothing. The link address of G17 is therefore proved on the download link of
  `files.html`, whose `href` arrives absolute.
- `r2/guard-frame.html` frames `r2/guard-facts.html`, which has two buttons named "결제하기"
  (the form's and the picture button); the frame case takes the form's.
- `preflight` on a page the server answered as a check says `allowed` for `press Enter` and
  `type` (each of 403, 429, 503), while `act` refuses them with `bot_check`: known, in
  `m2-control.md` "What remains of B3" ("The refusal is not in `preflight`").

### For the other sides (outside my files)

- **The MCP tool descriptions** (`nb-api/src/schema.rs`, now the closer's) say nothing of
  what R2 added. Proposed text, to add as the owner sees fit:
  - SNAPSHOT, after "…and its state.": "A line marked [bot check: for a person], and the
    [note] above the outline, mean a CAPTCHA or a block page: nothing in it has a ref; call
    request_help or go elsewhere. A closed select says options=N; choose with a select step
    by the option's text, or read them with extract form. A ` · ` inside a name is where the
    page draws its parts apart; it is part of the name as shown. [not shown] marks a control
    the page does not draw."
  - ACT, after "…may stop with approval_required…": "A step whose page has not answered yet
    ends `ok` with "no change seen yet": wait for what you expect (until) rather than doing it
    again. Input on a bot check is refused with bot_check." And after the call limits: "busy
    means too many calls at once: wait a second and send the same call again."
  - The error sentences of `busy` and `bot_check` are already in `nb-api/src/error.rs`.
- The 16-call limit is the agent scope's on TCP (`http/access.rs`); the sockets the CLI and
  `nodeul-browser mcp` use by default are not under it. A CLI tool call over `--tcp` refused
  `busy` exits 3 like any refusal; no case covers the CLI over TCP.

### Not verified

- **G13** (the target looked at again right before the input): a hit test milliseconds after
  the guard asks; no page makes that race happen on demand. Unit tests only.
- **W6** (a picture that never comes), **W3** (bounded records, the cap), **W5** (reusing the
  before picture, waiting only when needed): no deterministic way from outside; W5 is covered
  only as far as the trace cases see two pictures per act.
- **W8**'s shutdown half (a preflight told of the stop); only the cancel half runs.
- **G9**: the opener of a blank page and a dialog inside a frame (the closer's part).
- **G8** inner node: proved with a picture that fills its button; a `role=button` card whose
  inner `<span>` is hit is only in the unit test.
- **B3**: `preflight` on a check page (see above), `upload`, and a block text a script writes
  later.
- **B4** (overflow box left scrolled): not started on the product side; no case.
- The tool descriptions above; MCP clients' handling of `busy`.
- Korean typed key by key through RFB (only a pasted Korean text is proved).
- amd64; `cargo deny` (D's); `cargo test --workspace` (only my three crates and their gates:
  clippy pedantic, unit tests, rustfmt, taplo, shellcheck).

## What part 2 changed

1. `image/openbox.xml`: the `Frame` context is gone (D's item 1), with a comment saying why.
   Proved both ways by `live::a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can`
   on `fixtures/live.html`, whose field does not focus itself: on `:harness` a left click
   through the live view focuses "라이브 입력" (`포커스: 라이브 입력`, `마우스 클릭: 1`) and
   the typed keys land there; on `:realsite` (the old openbox file) the same case fails at
   `포커스: 라이브 입력` (log `scratchpad/h2/live-oldopenbox.log`). No image was rebuilt for
   that: the e2e container of `:realsite` ran on my port and name and was removed.
2. `dev/build.sh` (and `dev/image.sh` through `release_binary()` in `common.sh`) take the
   binaries from `$CARGO_TARGET_DIR` when it is set. Sizes of this tree (aarch64, static
   musl): daemon 4,526,760, CLI 1,921,848, fixture server 1,020,896 bytes.
3. CLI: `state`, `control take|release|pause|resume`, `live-token`, `preflight`, `approve`,
   `events`, `trace`, `screenshot`, `act --approval | --approval-file`; `request-help` with no
   client limit. AGENTS.md "The `nodeul-browser` CLI" lists them with their exit codes.
4. MCP: `request_help` is a real, unlimited call; `act` passes `approval` on; the new error
   codes come back as tool errors; a loose refusal is shown as `code: message` with both
   escaped (`PageText`), so a page's text cannot open a line of its own. Only the daemon's
   `text` is ever shown to the model, never `data`.
5. e2e: 24 new cases in the main phase, 1 new restart case, 6 in a new settings phase, 7
   existing cases adapted (table below). `dev/e2e.sh` runs two phases, each on a fresh
   container and volume.
6. Fixtures: `live.html` and `help/sign-in.html` (README group 22), index entry; README row of
   `r1/dialog-mousedown.html` updated to the behaviour of this tree (decision 12: the release
   is sent after the dialog closes, so the click follows).
7. `crates/nb-e2e` gained the dependencies `futures-util` and `tokio-tungstenite` (both from
   `[workspace.dependencies]`, already there for nb-live); `Cargo.lock` gained the two lines
   in nb-e2e's entry. No root `Cargo.toml` change, no `deny.toml` change.

## Decisions (where the build differs from the plan)

- **Main phase with the defaults** (every category `ask`), as the coordinator ruled: the M1
  cases that click guarded controls approve through `Session::run_approved(steps, by)` (act,
  stop at `approval_required`, approve the id bound to the next call and step, act again
  with the token, return the data and the facts). The short limits live only in the
  settings phase; the main phase keeps 600 / 600 / 300 s, so no main case races a limit.
- **Settings phase**: `NODEUL_BROWSER_GUARD_DESTRUCTIVE=deny`,
  `NODEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost` (ORIGIN_B, every port; G's hosts match any
  port, so no `/etc/hosts` name is needed), `HELP_TIMEOUT=15`, `CONTROL_IDLE=20`,
  `APPROVAL_TTL=10`. Each case asserts `NODEUL_BROWSER_E2E_PHASE=settings` first, so it fails
  at once against a default daemon instead of waiting 10 min.
- **Tokens**: `approve` and `live-token` print the token alone on stdout (details on stderr),
  or with `--out FILE` write it to a new 0600 file (`create_new`, made before the daemon is
  asked and removed again if the daemon refuses) and print the details. `--json --out`
  prints the body without `token`. Scripts and tests here use `--out`; the e2e library asks
  the daemon over HTTP and keeps tokens in memory, never in a message or a log.
- `trace` saves pictures with `--before FILE` and `--after FILE` (new files), not a
  directory. `screenshot --out -` writes to stdout unless it is a terminal.
- `events` prints `nodeul-browser: subscribed to the events of …` on stderr when the
  daemon's `: subscribed` comment arrives, so a script knows when to act; `--timeout` ends
  with exit 1, the end of the stream with exit 3.
- Exit codes: 409 and the daemon's own 404 (an approval or trace not there) are 1, "it did
  not happen"; a 404 without the daemon's JSON body (no such route) stays 3.
- Client limits: tools 250 s, `request_help` and `events` none, the other calls 30 s.
- No `notifications/progress` while `request_help` waits (planned, not built; see "Not
  verified").

## Behaviour found and pinned (no test weakened; the expectations were wrong)

- After `request_help`, the first `control_changed` (agent -> help_requested, reason
  `help_requested`) comes after the `help_requested` event, and the withdrawal goes
  help_requested -> agent.
- Approving an id that was approved and not used yet gives a new token and **replaces** the
  old one: the old token is then refused with "the approval token was replaced by a newer
  approval". D's route table says 404 for "used"; an approved but unused id is not used.
- A pending approval lives 24 h (`PENDING_LIFE`); `NODEUL_BROWSER_APPROVAL_TTL` is the
  token's time only. `settings::an_approval_expires_after_its_time` pins both: the token is
  refused after 11 s ("the approval token expired; step 1 is payment …"), and an id asked
  for before the wait can still be approved and its token pays.
- A stop answers running calls `cancelled` with "the browser service is stopping".

## Cases

"New" are the M2 cases; "adapted" were there and changed for M2. All `#[ignore]`d; run by
`dev/e2e.sh`. Phase: main (defaults), restart (`tests/restart.rs`, main container), settings.
Results: run 1 / run 2 of the whole suite.

| case | phase | what it checks | result |
|---|---|---|---|
| **live** (`tests/e2e/live.rs`) | | | |
| `a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can` | main | RFB 3.8 handshake; a viewer and a controller in AGENT, and the viewer after a take, send nothing that arrives; the controller's click focuses a field that does not focus itself, then (100 ms after a round trip) its keys arrive; after release nothing arrives. The openbox proof | pass / pass |
| `the_relay_closes_on_what_it_does_not_take` | main | message type 251 and others: 1008 naming the type; negative ClientCutText 1008 "the extended clipboard is not offered"; over 65,536 bytes 1008; a text frame 1003; unknown token 401; plain GET 400 | pass / pass |
| `eight_live_connections_share_the_display_and_a_ninth_is_refused` | main | 8 connections of one viewer token at once, each with updates; the 9th 503; places free within 5 s of closing | pass / pass |
| `the_clipboard_goes_in_and_never_out` | main | the page's copy reaches no viewer within 3 s (no ServerCutText); the controller's ClientCutText plus Ctrl+V lands in the field (ASCII) | pass / pass |
| `live_tokens_expire_and_the_log_keeps_none` | main | a 2 s token is 401 after expiry; an open connection outlives it; no live token in the daemon's log (compared in memory) | pass / pass |
| **control** (`tests/e2e/control.rs`) | | | |
| `a_take_stops_a_batch_after_the_step_that_runs` | main | a take 500 ms into `[wait 1500, click 클립보드에 복사, wait 100]`: `human_in_control` within 3 s, step 1 ok and the others not run, no observation, the button never clicked | pass / pass |
| `while_a_person_has_the_browser_every_tool_is_refused_at_once` | main | snapshot, act, find, extract and request_help each `human_in_control` in under 1 s; screenshot and preflight 409; after release the first result begins with the `[control]` span line, once, and refs from before are gone | pass / pass |
| `a_paused_agent_is_refused_until_it_is_resumed` | main | `paused` for every tool; take from PAUSED; span line "had paused the agent" | pass / pass |
| `transitions_the_state_does_not_allow_are_409_and_change_nothing` | main | release in AGENT, resume in AGENT, pause in HUMAN, take in HUMAN: 409 `wrong_state` with the daemon's sentence, state unchanged | pass / pass |
| `the_state_names_the_holder_the_tabs_and_the_last_time_a_person_had_it` | main | `/v1/state` fields after a take and release with two tabs | pass / pass |
| `the_control_plane_takes_the_control_scope_or_a_controller_token_only` | main | on nine control routes: the agent token 403, no token 401, a viewer's live token 401 (403 on take); a controller's token takes and releases and is the holder, is 401 elsewhere, and only the holder's token releases | pass / pass |
| **help** (`tests/e2e/help.rs`) | | | |
| `a_person_signs_in_through_the_live_view_where_the_agent_may_not` | main | the agent's fill of the password is `secret_field` with no approval facts; `request_help` blocks; only snapshot works meanwhile; a controller takes, clicks and types id, password and code through RFB, releases with a note; the help result is `handed_back` with by, note, waited; the page says `로그인했습니다: nodeul-user (비밀번호 8자, 인증번호 6자)` | pass / pass |
| `a_cancelled_help_request_is_withdrawn_and_its_id_answers_from_the_journal` | main | `/v1/cancel` -> `cancelled`, back to agent; the same call id answers from the journal and asks nobody | pass / pass |
| `a_client_that_hangs_up_withdraws_its_help_request` | main | closing the connection withdraws it (the MCP cancel path) | pass / pass |
| **approvals** (`tests/e2e/approvals.rs`) | | | |
| `a_payment_waits_for_a_person_and_runs_once_with_the_token` | main | facts, `[approval]` line, `approval_needed` event equal to the facts; a second approval replaces the first token; the bound token pays once, the receipt names who approved; reuse and the replaced token refused | pass / pass |
| `a_token_opens_only_its_call_step_page_and_target` | main | another call, another step, after "쿠폰 적용" (`page_changed` naming the field that differs), a token not issued here: each refused, nothing clicked | pass / pass |
| `preflight_judges_against_the_page_as_it_is_and_touches_nothing` | main | verdicts per step; the id preflight gives can be approved; nothing on the page changes | pass / pass |
| `each_kind_of_step_that_changes_something_is_asked_for` | main | publish (게시, Enter in 메시지 입력), account_change (저장), destructive (해지, 삭제 with its row as context), file_transfer (upload, download) | pass / pass |
| `harmless_buttons_are_not_asked_for` | main | search, paging, 더보기 and the precision probes run without asking | pass / pass |
| **trace** (`tests/e2e/trace.rs`) | | | |
| `an_act_leaves_a_trace_with_a_picture_before_and_after` | main | record fields, steps as the result echoed them, snapshot id; both pictures JPEGs of the viewport | pass / pass |
| `no_picture_is_taken_while_a_person_has_the_browser` | main | no file written under `/data/trace` while HUMAN | pass / pass |
| `a_screenshot_is_the_page_now_without_the_browsers_bars` | main | a JPEG of the page's viewport (1280 wide, 600 to 800 high: no browser bars), also for `?tab=`; another parameter 400 | pass / pass |
| `an_event_stream_outlives_the_limits_on_idle_and_half_sent_requests` | main | 70 half-sent heads (past the 64-connection cap and into the 10 s head limit); the subscriber still gets the next `control_changed` | pass / pass |
| **cli** (`tests/e2e/cli.rs`) | | | |
| `the_control_commands_work_against_the_daemon` | main | the CLI inside the container as the daemon's user: preflight, approve `--out` (0600, owner `browser`, the token neither on stdout nor on stderr), a refused approve leaves no file, `act --approval-file` pays, trace with both pictures, screenshot, state, `events --until` sees the take, a second take exits 1, release, `events --timeout 1` exits 1, live-token `--out` and alone on stdout | added after run 1 / pass |
| **adapted** | | | |
| `http::every_refusal_is_a_json_error_body_on_tcp_and_on_the_agent_socket` | main | `request_help` now 400 for bad arguments; on `agent.sock` the control routes, the live view and the screenshot are 403 `forbidden` | pass / pass |
| `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed` | main | "주문 취소" approved first (destructive); `누름 1, 뗌 1, 클릭 1` | pass / pass |
| `api::a_download_is_an_event_not_a_navigation` | main | the download link approved first (file_transfer) | pass / pass |
| `api::a_call_running_when_chromium_dies_ends_with_browser_restarted` | main | also a `browser_restarted` event with a higher restart count | pass / pass |
| `secrets::echoed_text_is_cut_and_hidden_where_it_did_not_go_in` | main | greps `/data/journal` and `/data/trace`: the call id is found, the texts are not | pass / pass |
| `users::the_volume_and_the_run_directory_are_the_daemons_alone` | main | `/data/trace` 700 browser | pass / pass |
| `restart::a_stop_cancels_the_calls_and_closes_half_sent_requests_within_seconds` | restart | pins "the browser service is stopping" | pass / pass |
| **restart** (new) | | | |
| `a_restart_gives_the_browser_back_to_the_agent_and_forgets_approvals` | restart | take, stop, start: state agent, no holder, no help; approving the old id is 404 `invalid_argument` | pass / pass |
| **settings** (`tests/settings.rs`) | | | |
| `a_denied_category_is_its_own_error_and_asks_nobody` | settings | 해지 -> `denied_by_policy` "step 1 is destructive (…), which this browser does not do", facts without an id, no `[approval]` line, no event within 1 s, preflight `denied`, the row untouched; 저장 still asks | pass / pass |
| `a_strict_origin_guards_a_bland_confirm` | settings | `pay/window.html` "확인" on ORIGIN_B -> `approval_required` payment with `"localhost", the page's origin, is on the strict list`; the same page on ORIGIN_A runs | pass / pass |
| `nobody_came_is_a_result_and_not_an_error` | settings | ok, `nobody_came` after 15 to 18 s, "[help] nobody took over within 15 s", changes help_requested then `help_timeout` | pass / pass |
| `a_person_who_sends_nothing_loses_the_browser_at_the_idle_limit` | settings | pointer moves every 4 s keep it past 20 s; update requests are not input; then back to agent, reason `idle`, nobody named; the next result's span line says "did not hand it back: it came back when they sent no input" | pass / pass |
| `help_taken_without_a_live_view_comes_back_at_the_idle_limit` | settings | a take with the control token during help, then nothing: `left_idle` by 운영자, idle 19 to 25 s | pass / pass |
| `an_approval_expires_after_its_time` | settings | see "Behaviour found" | pass / pass |

CLI and MCP unit and fake-daemon tests (`cargo test -p nb-cli`): 19 + 7 + 25 pass (one or more
per new command; the token on stdout or in a 0600 file; a refused approve leaving no file;
events read block by block and their timeout; request_help unlimited; the guard's and the
person's refusals as tool errors; escaped refusals).

## For the other sides (outside my files; someone else has to change it)

1. **L (nb-live), pasting**: `ClientCutText` is Latin-1 and the extended clipboard is
   refused, so a pasted Korean name or address arrives garbled (D's item 3). The e2e
   clipboard case pastes ASCII only and so does not see it.
2. **L (nb-live)**: no lookup of a live token by id, so `take` with a `live_token` id nobody
   holds gives a HUMAN in which no connection may send input (D's item 7). Not tested.
3. **G (nb-guard)**: no list of waiting approvals (D's item 5); a viewer that opens late
   cannot show what waits. Ruling 18 of `r2-fix-plan.md` (16 new pending approvals a minute
   per daemon) will matter for e2e: the approvals cases make several a minute; part 3 must
   space them or count on the cap.
4. **D (route table in `m2-control.md`)**: the approvals row says 404 for an id that is
   "unknown, expired or used"; an approved but unused id can be approved again (replace).
   Worth one line there.
5. **D (nb-api)**: `ApprovalResponse` and `LiveTokenResponse` derive `Debug` with the token
   in it, so any `{:?}` prints it. It happened once here: an `expect_err` on an approval
   that the daemon gave printed the token into a scratchpad log (a container long gone;
   the line is redacted). The harness now never formats those types
   (`control::approve_refused`, no `assert_eq!` on tokens). G's ruling 19 covers nb-guard;
   the same belongs on nb-api's response types.
6. **Coming in the R2 fix round** and so not adapted here (part 3, per `r2-fix-plan.md`):
   the live token in `Sec-WebSocket-Protocol` (nb-e2e's RFB client sends `Authorization:
   Bearer`), one connection per controller token (the eight-connection case opens several
   with one token), no click after a dialog on mousedown (the adapted dialogs case pins
   `클릭 1`), trace pictures skipped after a hand-back.

## Not verified

- **amd64**: every run is arm64 on this Mac; the x86_64 image was neither built nor run here.
- **The CLI's control commands as nobody or over `--tcp` from the host**: the e2e case runs
  them as the daemon's user inside the container; `--tcp` with the control token is tested
  only against nb-cli's fake daemon.
- **Real MCP clients and `request_help`**: whether Claude Code (or another client) gives up
  on a tool call before the daemon's help timeout. No progress notifications are sent; a
  client with a shorter tool timeout than `NODEUL_BROWSER_HELP_TIMEOUT` will cancel the
  request, which withdraws it. QA should set `MCP_TOOL_TIMEOUT` above the help timeout.
- **Korean through the live view**: every key the e2e cases type through RFB is ASCII
  (keysyms for Hangul, an input method in the container, and Korean pastes are untested).
- **The viewer page** `/live/` (noVNC) in a real browser: e2e speaks RFB itself and never
  loads the page. The coordinator plans that in the browser pane.
- Timing margins: the settings cases assume a quiet machine (help ends within 3 s of 15 s,
  idle within 19 to 25 s); under load they can fail without a fault in the daemon.
- `cargo deny`: not run by me (deny.toml is D's); the two nb-e2e dependencies are already
  workspace dependencies used by nb-live.

## How to run

```sh
S=/private/tmp/claude-501/s/554881358648/scratchpad   # my snapshot and target dir
cd $S/m2base && CARGO_TARGET_DIR=$S/target-h NODEUL_BROWSER_IMAGE_TAG=harness \
  NODEUL_BROWSER_E2E_NAME=nodeul-browser-e2e-h NODEUL_BROWSER_E2E_PORT=17318 \
  dev/e2e.sh --no-build [NAME...]
```

`dev/e2e.sh NAME...` skips a test file, or a whole phase, with no matching case; the settings
phase alone takes about 100 s. Part 3 ran the same from the checkout itself (`cd
nodeul-browser`), after `dev/build.sh --fixture && dev/image.sh --no-build` with the same
`CARGO_TARGET_DIR` and tag; the whole suite takes about 12 min, `guard::past_16…` alone
about 70 s. Smoke: `NODEUL_BROWSER_IMAGE_TAG=harness NODEUL_BROWSER_SMOKE_NAME=nodeul-browser-smoke-h
NODEUL_BROWSER_SMOKE_PORT=17319 dev/smoke.sh --no-build` (about 2 min).
