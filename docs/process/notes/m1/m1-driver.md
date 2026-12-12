# M1 driver side: notes (driver implementer)

Owns: `crates/nb-driver/`, `crates/nb-daemon/`, `crates/nb-api/`, `crates/nb-cdp/`.
Resume from this file plus the code. Stages: (a) tab model + snapshot + refs, (b) actions,
barrier, settle, `act`, (c) `find`, `extract`, (d) journal, cancel, restart, (e) measurements
and cleanup.

## For the harness side

Wire-visible things. Everything else in `nb-api` is as M0 left it. Newest decisions first in
each group.

R1 fix round (2026-12-04): what changed on the wire. One line per finding, with evidence and
tests, is in `docs/process/notes/review-1/r1-response-driver.md`; this list is what an e2e case or a client
can see.

- Results of `act`:
  - A batch's middle steps do not wait for the 300 ms quiet window: "settled after" of a
    middle `fill`, `type` without Enter, `hover`, `scroll` is a few ms, of any other middle
    step about 100 ms when the page did nothing. The last step is as before.
  - Head line: `· step 2 not run` / `· steps 2-3 not run` also when no step failed (the call
    was cancelled or stopped between steps), and then a line `[stopped] code: message. Next
    step.` says why.
  - Echoed text of `fill`, `type`, `dialog` is cut to 40 characters and `… (N chars)`; a
    step that failed or never ran has `<hidden>` in its place, in the line (`1 type <hidden>
    failed: …`) and in `data.steps[].step.text`.
  - `cancelled: stopped on request. The call was cancelled; do not run its steps again unless
    you are asked to.`
  - `not_found: tab tN closed during the call, and the steps left were for its page`; the
    steps left are not run and go to no other tab.
  - `secret_field` messages: `X takes a secret`; `the focus is in X, which takes a secret`;
    `X became a field for a secret as it was filled`; `the page moved the focus to X, which
    takes a secret, and the text was kept out of it`.
  - `check`: `not_editable: X was clicked and is still not checked; it does not become
    checked by a click`; `check` with `false` on a radio is refused before the click
    ("choose another option of the group").
  - `stale_ref: eN (role "old") is now role "new": the page put something else in its
    place` when the node of a ref shows something else (was: acted on). `stale_ref: eN is no
    longer kept: its document is gone, or it was last shown too long ago` for a ref the
    table forgot.
  - `timeout: another call was still running after 120 s and this one did not begin`.
  - `timeout: tab tN got no answer from URL within 10 s` from `until` and `wait` while the
    tab is on its way to a page.
  - `blocked_url: tab tN went to URL: WHY; the tab shows about:blank instead`, with
    `[events] blocked: tab tN went to URL, which this browser does not open, and shows
    about:blank instead` and `{"type":"blocked","tab":"tN","url":"…"}` in `data.events`. WHY
    is the sentence `goto` gives for the address, or `it was answered by ADDRESS, a private
    address, which this browser never opens`.
  - Navigations of frames are no longer in a step's receipts as "navigation, new document";
    only the top frame's are.
  - `download: "file name"` has the name in quotes.
  - A step whose page draws in a shadow root that was attached late now waits for it.
- Results of `snapshot` and observations:
  - `[beside] N headings, N links, … left or right of the view; snapshot mode full lists
    them`, before `[above]`; `beside` in `data` with the same shape as `above`.
  - `iframe` lines can end ` [still loading]` or ` [not shown: this browser does not open its
    address]`; such a frame has no lines under it.
  - `[note] this tab went to URL: WHY; it shows about:blank instead` while a tab shows the
    blank page that replaced a refused document.
  - `[note] the page kept loading new documents while it was read; …` on the third attempt;
    `timeout: tab tN kept loading new documents and could not be read in 3 attempts`.
  - Fields drawn with `-webkit-text-security` are `secret` (`value=<hidden>`).
  - `<hidden>` inside the names of cells, rows, buttons and groups that hold a filled
    secret field.
  - Menus shown by `visibility` alone are seen after a `hover`.
- All tools: control characters and direction controls in page text are written `\u{…}`
  everywhere (in names they were dropped already); error messages are one line; hints are
  cleaned like names. `extract` text and table rows: a content line that begins with `[` is
  written `\[…`; a page that starts inside a line begins with `…`.
- Schema: `wait.ms` has no fixed maximum (the description names the step limit).
- Daemon: `counters.json` is written before the first call, and tab, ref and snapshot
  numbers skip ahead at every restart (refs by up to 4,096). `browser_restarted: the act
  with call_id X began before the browser service restarted; how far it got is not known,
  and it was not run again` (also `… broke off inside the browser service; …`). An `act`
  whose numbers could not be saved after it ran keeps its result, without the observation,
  and ends `[note] the page is not shown, because …; take a snapshot to see it`. The
  journal holds no arguments (a fingerprint only).

Fixture pages under `fixtures/r1/` (mine; fold them into the site as you see fit) and the
e2e case each is for. The page script and Chromium's own behaviour have no unit tests in
the crates, so these cases are the only tests of the marked (*) ones.

- `secret-on-focus.html` (*): a text field that becomes `type=password`, and one that
  becomes `autocomplete=one-time-code`, when it gets the focus. `fill` and `click` + `type`
  must fail `secret_field`; `#landed` must show 0 characters.
- `secret-advance.html` (*): digits typed into the first field move the focus to a password
  field after 6. `type` of 13 digits must stop with `secret_field`; the password field stays
  empty (`#landed`).
- `secret-enter.html` (*): Enter in the id field moves the focus to the password field.
  `type "id\npw"` must stop with `secret_field` at the unit after Enter.
- `secret-keydown.html` (*): the focus moves to the password field on `keydown`, before the
  driver can see it. `type` and `press 5` must leave the password field empty and fail
  `secret_field` ("…the text was kept out of it").
- `secret-names.html`: `cc-csc`, `one-time-code` inputs inside a table cell, a button and a
  group that the rows label; the fields come filled. No result of `snapshot`, `find`,
  `extract` may hold `739` or `482913`; the paragraph where the page prints the card number
  itself stays. Also the D1 case: after a refused `fill` of a password, grep
  `/data/journal` for the text (the unit test does it without a browser).
- `text-security.html` (*): PIN fields masked with `-webkit-text-security`. The outline says
  `secret`; `fill` and `type` fail `secret_field`; `#landed` stays `4/0` (the 4 is the
  page's own value).
- `hover-visibility.html`: a CSS-only menu, `li:hover > ul { visibility: visible }`. After
  `hover` on "패션" the observation lists "여성 의류" and "남성 의류" (R3 asks for this case).
- `late-shadow.html` (*): "상품 카드 불러오기" defines a custom element 0.2 s after the click;
  "배송 위젯 불러오기" attaches a shadow root to a plain div 0.2 s after the click; both draw
  only inside the root for 1.5 s. A `click` with an observation must show "… 준비됨" and the
  button inside, not "불러오는 중".
- `sideways.html`: a 12-item rail 4,200 px wide. A viewport snapshot must have the `[beside]`
  line and `full` must list all 12.
- `hostile-text.html`: text, cells, alt text, a title, names, a hint, an id, a value, a link
  and an alert that begin like the tool's own lines or carry ESC/OSC sequences, U+2028,
  U+2029, U+0085, VT, FF and direction controls. No result may hold a control character
  other than `\n`, and no content line of `extract` may begin with `[`.
- `goes-inside.html` (*): `?to=ADDR` gives a link and a button to ADDR; `&auto=1` goes there
  by itself after 0.2 s; `&frame=1` puts ADDR in an iframe. With ADDR at an address `goto`
  refuses that still answers inside the container (its own non-loopback address and port
  7310, `/readyz`): the click and the automatic navigation must end `blocked_url` with the
  tab at `about:blank`; with `&frame=1` the `iframe` line must end `[not shown: …]` and the
  body of `/readyz` must be in no result. The case by server address needs a name that
  resolves inside (a line in the container's `/etc/hosts`): `goto` to that name must fail
  `blocked_url: … it was answered by …`. Containers started with
  `BUDEUL_BROWSER_ALLOW_LOOPBACK=1` still open the fixture origins.
- `slow-load.html`: an image from `/slow?ms=8000` holds `load` back; used to read what
  `Page.setLifecycleEventsEnabled` replays (read finding 6). No case needed.
- For C3, no page of its own: on `frame-cross-origin.html`, send the frame of the other
  site to `/slow?ms=5000` from inside it; a snapshot within those 5 s must return at once
  with ` [still loading]` on the `iframe` line.

Settings (`crates/nb-daemon/src/config.rs`):

- **`BUDEUL_BROWSER_ALLOW_PRIVATE` is gone; `BUDEUL_BROWSER_ALLOW_LOOPBACK=1` replaced it**
  (coordinator decision, 2026-12-04). It lets `goto` and `tab new` open this container's own
  loopback only: 127.0.0.0/8, `::1`, `localhost`, `*.localhost`. No setting opens private
  (10/8, 172.16/12, 192.168/16), link-local (169.254/16, fe80::/10), shared (100.64/10), ULA
  (fc00::/7) or unspecified addresses, nor IPv4-mapped forms of them. The daemon refuses to
  start (exit 2, naming the variable) while `BUDEUL_BROWSER_ALLOW_PRIVATE` is set to anything
  but `0` or `false`, so a deployment does not run believing it has what it asked for.
- The rule reads the host the way Chromium does (`crates/nb-driver/src/address.rs`):
  `2130706433`, `0x7f.1`, `0177.0.0.1`, `127.1`, a trailing dot, percent escapes and upper case
  all come to the same host before the decision, and the browser is handed the address written
  in that form. Only `http` and `https` pass (an address without a scheme is read as https).
  The host is what follows the last `@`, so `http://example.com@127.0.0.1/` is 127.0.0.1.
- Host names are not resolved before a `goto`. Since R1 (decision C2) every document that
  commits is judged again, by its address and by the server that answered it, so a name
  that resolves to a private address, a redirect and a link on a page all end `blocked_url`
  with the tab at `about:blank`. The refused document has been requested by then, and
  requests a page makes without showing a document are out of reach: the pod's network
  policy stays the control for those.
- `BUDEUL_BROWSER_TAB_LIMIT` (1-64, default 8), `BUDEUL_BROWSER_STEP_TIMEOUT` (seconds, 1-120,
  default 10), `BUDEUL_BROWSER_BATCH_TIMEOUT` (seconds, 1-120, default 30).
- The daemon creates `/data/journal` at start and does not start when it cannot read the
  journal or `counters.json` there (see "Journal" below).

Routes:

- `GET /readyz` (no token, like `/healthz`): 200 `{"ok":true,"browser":"running"}` only while
  Chromium is attached and running; 503 with the same body shape while it starts, restarts or
  stops. `/healthz` is always 200 while the daemon lives.
- `POST /v1/tools/{snapshot,act,find,extract}`. Body `ToolRequest<Args>`. A body that is not
  that, arguments `check()` refuses, and for `act` what this daemon's settings refuse (a `wait`
  longer than a step may take, a key `press` does not know): HTTP 400
  `{"ok":false,"error":{"code":"invalid_argument",..}}` (`ErrorResponse`), and the `call_id`
  is not used up. Everything else: HTTP 200 `ToolResponse<Data>`.
- `POST /v1/cancel` (control scope: control token or `control.sock`). Body `CancelRequest`:
  `{"call_id":"..."}` cancels the running calls with that id, `{}` every running call. Answer
  `{"cancelled":[ids]}`, each id once, empty when nothing matched. It reaches calls that wait
  for their turn too. A body that is not JSON of that shape (an empty body included): 400
  `invalid_argument`. A cancelled call answers its own request with `cancelled`.
- `request_help` is not routed (M2): 404.

`act` and the journal (design §4.8):

- A repeated `act` under the same `call_id` and the same arguments gets the bytes of the first
  response: at once when that call is done, when it is done if it still runs.
- "The same arguments" means equal after parsing: spacing, key order and a default written out
  (`"observe":"viewport"`) make no difference.
- Other arguments under a known `call_id`: HTTP 200 `call_conflict`, nothing done, whether the
  first call is running or finished.
- A `call_id` whose `act` began before the daemon stopped and has no result: HTTP 200
  `browser_restarted` ("the act with call_id X began before the browser service restarted; how
  far it got is not known, and it was not run again"), every time it is asked.
- Closing the connection of the request that began an `act` cancels it; its `cancelled`
  result is journaled, so a retry under the same `call_id` gets `cancelled`, not a second run.
  Closing the connection of a request that only waits for someone else's call cancels nothing.
- **`snapshot`, `find` and `extract` are not journaled**: a repeated `call_id` runs them again.
  Their `call_id` is used for `POST /v1/cancel` only. (Deviation from "every call" in §4.8;
  reason under "Deviations".)
- Chromium dying while a call runs ends the call with `browser_restarted`, also in the middle
  of a plain `wait`. The next call waits up to 15 s for the new browser.

`nb-api` changes (all additive unless marked):

- `ErrorCode::CallConflict` (`call_conflict`).
- `SnapshotData.notes: Vec<String>` (omitted when empty): head lines `[note] ...` after
  `[view]` and before `[above]`.
- `ActData.until: Option<UntilOutcome { waited_ms, error }>`; `Receipt::Unsettled { after_ms }`
  (`still busy after N ms`) beside `Receipt::Settled`; text lines `[until] ok after N ms`,
  `[until] failed: ...`, and `[stopped] <error>` when every step ran and the call was cancelled
  or lost its browser in the last wait.
- `find`: `Position::Clipped` (`scrolled out of view`: clipped by a scroll area or a frame, or
  beside the viewport) beside `Hidden` (`not shown`: no box); `Display for Position`
  (`1,240 px above`, `in view`, `12 px below`); `FindData::head(&args)`, `FindMatch::place()`.
- `extract`: `ExtractWhat::as_str()`, `ExtractData::head(what, scope)`, `ExtractData::tail()`.
- `nb_api::Quoted` is exported.
- `nb_driver::Refused.facts` is `Option<Box<StepFacts>>` (M2's guard builds it).

Text grammar as the daemon writes it (pinned by `crates/nb-driver/testdata/pages/*.txt` and by
the unit tests in `nb-api`):

- Outline: `- role "name" [ref=eN] [level=N] <states> value="..." hint="..." [hidden: N above, M below, K beside]`,
  two spaces of indent per level. States in this order: `checked`|`mixed`, `selected`,
  `expanded`|`collapsed`, `pressed`, `disabled`, `readonly`, `required`, `invalid`, `focused`,
  `clickable`. A secret field has `secret value=<hidden>` (filled) or `secret empty` in place
  of `value=`. `[level=N]` only on headings and tree items. A table row of plain cells is one
  line: `- row "1 | 서울 | 47 | 1,250원"` (up to 200 chars; longer rows and rows with controls
  keep `cell` lines). Native select options are listed under the `combobox` without refs
  (first 20, then `… N more options`); choose them with a `select` step.
- `act`: `[act] N of M steps ok · T ms` or `[act] stopped at step K of M · steps K+1-M not run · T ms`,
  then one line per step that ran: `K <step> ok -> <receipt>; <receipt>` or
  `K <step> failed: <error>`, then `[until]`, `[events]`, `[stopped]`, then the observation
  (the same lines a `snapshot` writes). Examples: `form-post.act-goto.txt`,
  `form-post.act-stopped.txt`, `form-post.act-dialog.txt`.
- `find`: head `[find] 2 matches for text "고래", role link` / `[find] 20 of 4,012 matches for
  ...; add a role or a longer text to narrow it` / `[find] no match for ...`; then one outline
  line per match followed by ` · under heading "x" · in view` (context, then position). A
  matching run of text is written `text "..."` with the ref of the element that holds it. With
  a role and no match: `[note] N element(s) of other roles say the text; find without role
  lists them`.
- `extract`: head `[extract] text of main [ref=e7] · 31,412 chars` (`· from offset 20000` on a
  later page), body, tail `[cut] showed 20,000 of 31,412 chars; continue with offset 20000`.
  Nothing of the kind asked is an answer, not an error: `[extract] no table in main [ref=e7]`.

What a caller should expect that the design does not spell out:

- A tab whose top frame waits for a navigation's answer cannot be read (Chromium holds its
  commands, see "Facts"). `snapshot` waits for the answer as long as a step may take (10 s),
  then returns the header, the last known `[view]` and `[note] the tab is waiting for URL to
  answer and cannot be read until it does; wait for it with a wait step, or go elsewhere`,
  with `ok: true`. `find` and `extract` in the same state fail with `timeout` ("tab tN is
  waiting for URL to answer and cannot be read until it does"). The observation at the end of
  an `act` waits 1 s for it, then is that header and note.
- A navigation step (`goto`, `reload`, `back`, `forward`) that gets no answer in the step's
  time fails with `timeout` "... did not answer within 10 s, and the load was stopped": the
  driver sends `Page.stopLoading`, so the tab stays the page it was and can be read at once.
  A cancelled `goto` stops the load the same way. A click whose navigation is still pending at
  the step's limit is not stopped and does not fail (implicit waits never fail): its receipt is
  `still busy after N ms`.
- A ref of a tab that was closed, used from another tab: `stale_ref` (the closed tab's
  documents are forgotten). A ref of an open tab used with another tab: `unknown_ref`
  ("eN belongs to tab tX, not to tab tY"). A number never given out: `unknown_ref`. After a
  restart of the daemon the refs of before are `stale_ref`, because the counter goes on above
  them.
- `timeout` of a `wait` or `until` names what was waited for and the page's title and address.
- `tab close` returns an observation of the tab that is active afterwards; its header counts
  the tabs that are left.
- One tool call at a time: a `snapshot` sent while an `act` runs waits for it.

Findings about the harness, for its owner:

- `popups::a_ninth_tab_is_refused` leaves eight tabs open, and `Session::reset` opens its new
  tab before it closes the old ones, so every case after it fails with `tab_limit` (34 cases
  in my first run). I run the suite with `--skip a_ninth_tab_is_refused`; the case itself
  passes.
- `selects::hover_opens_a_menu_whose_links_then_appear` fails on a race in the fixture, not in
  the driver (traced with a recorder in the page, n=1): the click on the submenu link lands and
  writes `카테고리: 가전` (t=889 ms), the handler hides the submenu, Chromium then fires
  `mouseleave` on `#cat-menu` 11 ms later because the pointer is no longer over a descendant,
  and that handler overwrites the status with `카테고리 메뉴가 닫혔습니다`. A person's mouse gets
  the same. Either the fixture keeps the status, or the case reads the status the click wrote.
- `users::nobody_reaches_the_tools_but_not_control_or_the_tokens` fails against my scratch
  container only because that one passes the tokens by `--env-file`; it needs `dev/e2e.sh`'s
  secrets and `_TOKEN_FILE` set-up.
- `cargo fmt --all` and `taplo fmt` were run on 2026-12-04 after stage (d); rustfmt changed
  only files of the four driver-side crates.

## For the daemon fixer

- `http/tools.rs` `act` does not cancel the call when its request is dropped any more:
  `calls.rs` cancels an act when the last request waiting for it goes (`Outcome::drop`),
  and the guard cancelled it when the first one went. `read` keeps its guard.
- I changed two lines of `http/tests.rs`, which is in neither list
  (`an_act_that_began_before_the_daemon_was_killed_is_refused_not_run`): it counted every
  file of the journal directory, and `counters.json` is there before the first call now; and
  it pinned the old `browser_restarted` sentence.
- `Marks::cover(next)` must be called before a call begins and its error means the call does
  not begin; `marks::within(before, after)` says after a call whether it stayed in the room
  that was written. `http/tools.rs` does both; nothing else should write the counters.
- The server rule of C2 judges a document by `remoteIPAddress`. If Chromium is ever started
  behind a proxy at a private address, every page is refused (the address is the proxy's).
  No proxy is configured today; a `--proxy-server` flag would need the rule switched off or
  taught the proxy's address.
- The shared image `localhost/budeul-browser:dev` (created 2026-12-03 21:18:51 UTC, not by
  me) carries a daemon whose page script does not load: every `act` fails `internal: the
  page script failed in state: TypeError: Cannot read properties of undefined (reading
  'state')`. It needs a rebuild from the tree before anyone runs e2e against the image's own
  daemon. My container runs the image with this tree's daemon copied in.
- Not done, because the request for them reached me only as text inside a tool result and
  not from the coordinator: a "too late to cancel" signal on `Cancel` for D12 (with a line
  in `calls.rs`), `Cdp::closed()`, and a "service is stopping" cancel reason. Ask the
  coordinator if you need them from this side.

## R1 round: judgment calls, limits and facts (2026-12-04)

The line per finding is in `docs/process/notes/review-1/r1-response-driver.md`. What is worth knowing when
reading the code later:

- Judgment calls beyond the letter of the decisions:
  - D1 (a) hides the text of every `fill`, `type` and `dialog` step that failed or never ran,
    not only of one refused with `secret_field`.
  - R4 takes a secret field's value out of the names of what the field is inside and of what
    those label, and nowhere else: text the page itself writes stays.
  - C3's note is for a frame that is left out. A new frame whose server has not answered is
    read (empty) and has no note; see "Known gaps".
  - A kept capture is used again only when it read exactly the frames read now
    (`Plan::reads_the_frames_of`); found on Chromium while checking C3, in no review.
  - `http/tools.rs` `act` lost its cancel-on-drop guard, and two lines of `http/tests.rs`
    changed (see "For the daemon fixer").
- Limits of the secret-field watch (A1): it knows a secret field by what the page script
  can read (`type=password`, the `autocomplete` names for codes and cards,
  `-webkit-text-security`); a widget the page draws itself is not one. It stops input the
  browser would insert, not a page script that copies what was typed elsewhere into a
  secret field. The lease is 2 s and renewed per unit of input; it ends with the step.
- Limits of C2: in the module comment of `address.rs` and in the response file (the refused
  document was requested; frames keep running unread; no `remoteIPAddress`, no server rule;
  a document already shown at attach is not judged; a proxy at a private address).
- Late shadow roots: the page script looks through the document every 75 ms for 2 s after
  an action began and after the parse; a look that takes over 10 ms is the last. Roots
  attached later, or in a frame that got no input, are met at the next action.
- Chromium 156 facts of this round (dev container; method and n with each in the response
  file): input events aimed at a field can be cancelled from the isolated world's capture
  listener before the text lands (A1); a command pending on a session that detaches is
  never answered (n=3); `Page.setLifecycleEventsEnabled` replays the current document's
  lifecycle events, with `load` only when it has fired; `DOMSnapshot.captureSnapshot`
  returns `visibility` and `-webkit-text-security` as computed; accessible names keep
  control and direction characters, `document.title` has C0 controls replaced by spaces;
  `Network.responseReceived` of a document reaches the client before `Page.frameNavigated`
  and carries `remoteIPAddress`; Chromium itself stops no navigation to a private address;
  a frame's session answers nothing while the frame is on its way to another document
  (4.5 s for a 5 s server), and a new frame of another site stays in its parent's process
  until its server answers; a root attached to an element that is already in the document
  makes no mutation record.
- Measurements before and after (n=20, medians): 8 `fill` steps on form-post 2,520 ms to
  351.5 ms (observe none), 2,524 ms to 359 ms (observe viewport); one `fill` 308.5 to
  313.5 ms; one `click` without navigation 315 to 315 ms, with navigation 528 to 528.5 ms;
  snapshot long-page with a kept capture checked by layout 107 to 113 ms; `extract` text on
  long-page 0.6 to 1.0 ms. The table is in the response file.

## Progress

- R1 fix round, closed on 2026-12-04: unit tests nb-api 41, nb-cdp 25, nb-driver 104,
  nb-daemon 58 (228, the daemon fixer's among them). `cargo fmt --all --check`, `taplo fmt
  --check`, `cargo clippy -p nb-api -p nb-cdp -p nb-driver -p nb-daemon --all-targets
  --all-features -- -D warnings`, `cargo deny check` and `dev/build.sh --fixture` pass. Real
  Chromium, the final build copied into `budeul-browser-dev`: e2e 72 of 73 (243 s, no case
  skipped), `tests/restart.rs` 2 of 2. The one that fails is
  `users::nobody_reaches_the_tools_but_not_control_or_the_tokens`, on my container only: it
  gets its tokens by `--env-file`, and the case wants `dev/e2e.sh`'s token files. The two
  M1 troubles below (`a_ninth_tab_is_refused` spoiling later cases, the hover menu race) are
  gone in the harness side's current cases. The lines below are the M1 state.
- Stages (a) tab model + snapshot + refs, (b) actions, barrier, settle, `act`, (c) `find`,
  `extract`, (d) journal, cancel, restart, (e) measurements: all done on 2026-12-04.
- Unit tests of the four crates: nb-api 34, nb-cdp 21, nb-driver 62, nb-daemon 33 (150).
  `cargo fmt --all --check`, `taplo fmt`, `cargo clippy -p nb-api -p nb-cdp -p nb-driver
  -p nb-daemon --all-targets --all-features -- -D warnings`, `cargo deny check` pass.
- Real Chromium: the harness side's e2e suite against my container (`budeul-browser-dev`,
  127.0.0.1:17310) through
  `/private/tmp/claude-501/s/554881358648/scratchpad/devfix/e2e.sh --skip a_ninth_tab_is_refused`:
  68 of 70 pass on the final build (215 s); the two that fail are a fixture race and my
  container's token set-up (see "Findings about the harness"). The skipped case passes when
  run alone, and `tests/restart.rs` (kill mid-`act`, clean restart) passes 2 of 2. So 71 of 73
  cases pass against this build.
- What the tests are:
  - `crates/nb-driver/testdata/pages/*.json` are recordings of fixture pages from real
    Chromium (`testdata/record.py NAME URL` through `/v1/dev/cdp`); the tests play them through
    `nb_cdp::fake` and compare what the driver writes with `*.txt`
    (`NB_UPDATE_EXPECTED=1 cargo test -p nb-driver` rewrites them; read the diff).
  - `settle.rs` tests: the barrier and the wait after an action over the fake transport, in
    virtual time (no navigation, a busy page, same-document, new document, no answer, never
    loads, given up, failed, dialog, closed tab, cancelled; the barrier's ordering property).
  - `act.rs` tests: whole `act` calls over the fake (goto and its text, a batch that stops, an
    address that does not answer, a cancelled goto, a failed navigation, a dialog on the way,
    the browser going away under a `wait`).
  - `nb-daemon`: `journal.rs`, `marks.rs`, `calls.rs`, and `http/tests.rs` (the routes over a
    daemon without a browser: `/healthz` and `/readyz`, cancel, replay, conflict, hang-up, a
    call from before a kill, 400s).
- nb-cdp gained: `Cdp::subscribe_all()` (one ordered stream of every session's events),
  `Cdp::round_trip` (a command whose answer carries a mark the dispatcher passes),
  `EventParams<'de>`, fake browser responders, protocol types for what the driver uses,
  `Page.stopLoading`.

## Facts measured on Chromium 156.0.8078.114 (dev container, raw CDP through /v1/dev/cdp)

- `Accessibility.getFullAXTree` on the page session returns only the root frame's document; a
  same-process child frame is an `Iframe` node without children and needs its own call with
  `frameId`. An out-of-process frame is not in the page session's `Page.getFrameTree` at all;
  it is an `iframe` target whose `targetId` is the frame id (n=1, frame-same-origin,
  frame-nested).
- The accessibility tree includes the content of closed shadow roots (shadow-dom.html: "닫힌
  shadow 입력", "닫힌 shadow 버튼" are there, n=1). `DOM.resolveNode` into an isolated world
  works for a node in a closed root, and walking up with `parentNode || host` reaches the
  document.
- `DOMSnapshot.captureSnapshot` bounds are document coordinates: unchanged after
  `scrollTo(0,100)`; `scrollOffsetY` reports 100. The box of node 0 (the document) is the
  viewport size (1280x713 at the default 1280x800 screen). One call returns the documents of
  all same-process frames; `contentDocumentIndex` links the frame element to its document.
  form-post.html: 2.5 ms, 12 KB (n=1).
- `DOM.getNodeForLocation` and `DOM.getFrameOwner` work without `DOM.enable`; `getFrameOwner`
  on the page session finds the owner of an out-of-process frame, also when the owner is in a
  same-process child frame.
- `Page.createIsolatedWorld` with the `worldName` of an
  `addScriptToEvaluateOnNewDocument {worldName, runImmediately}` script returns that script's
  world (same context id on every call), so the world's id needs no `Runtime.enable`.
- Target list of an idle browser also holds two `browser_ui` targets (omnibox popup).

- While a frame's navigation waits for its response, Chromium holds every renderer-handled
  command of that frame's own target session until the navigation commits, fails or is
  stopped (n=1 each, fixture `/slow?ms=`): `Runtime.evaluate` sent 1 s into a 6 s response was
  answered 5.03 s later; from a second session of the same target 1.02 s (until stopped); for a
  renderer-initiated `location.href` 5.02 s. An out-of-process frame that navigates slowly
  holds only its own session (4.51 s) while the parent's answers in 0.01 s; a same-process
  child frame that navigates slowly does not hold the page's session (0.01 s).
  `Page.stopLoading` is answered at once (0.01 s) on either session and ends the hold. Before
  the driver knew this, a `goto` to `/slow?ms=20000` reported `timeout` only after 20,030 ms,
  because the observation's commands queued behind the pending `Page.navigate`.
- `Target.targetInfoChanged` does not arrive on a connection that only auto-attaches (it needs
  target discovery), so a tab's title comes from the capture and, for a popup,
  from `Target.getTargetInfo`.
- A tab a page opens without an opener (`target=_blank rel=noopener`) has no renderer until
  its first navigation goes on, so the set-up commands of its session are answered only after
  `Runtime.runIfWaitingForDebugger`: waiting for them first waits forever. The resume
  therefore goes out behind the set-up commands without waiting for their answers; the browser
  handles a session's commands in order, so the target still runs set up.
- A dismissed `beforeunload` dialog leaves the navigation that asked pending in the events:
  nothing says it is over. The model ends it when `javascriptDialogClosed {result:false}`
  closes a `beforeunload` dialog.
- `DOM.getNodeForLocation` takes document coordinates (the viewport point plus
  `Page.getLayoutMetrics`' `pageX`/`pageY`), not viewport coordinates; the hit test through
  out-of-process frames adds each frame's box in its parent (`element.rs`, `hit` and `probe`).
- Mouse and key events sent on the tab's top session reach nested out-of-process frames, as a
  person's input does; no per-frame session is needed for input.
- `Input.insertText` alone fires `input` and no composition events. Hangul typed as a person
  does needs `Input.imeSetComposition` followed by `Input.insertText`
  (text-input.html's composition counters, n=1).
- The accessibility tree's `url` property of a link is the absolute address (used by
  `extract links`).
- `Runtime.addBinding`'s report carries the age of the change (the observer batches), so the
  model dates a DOM change at when it happened, not at when the report came.
- selects.html hover menu: see "Findings about the harness".

## Decisions where the design is silent

Structure:

- Crate `nb-driver` holds the model, the capture, the outline and the tools; `nb-daemon` only
  wires it to HTTP and to the browser's life cycle (`Driver::attach` after `Browser.getVersion`,
  `Driver::detach` when the process is gone). `nb-daemon/src/targets.rs` is gone.
- One event dispatcher, not backpressure. `Cdp::subscribe_all()` feeds one task
  (`dispatch::run`) that applies every event to the model under a `std::sync::Mutex` that is
  never held across an await. The queue from the pipe reader is unbounded because the reader
  also carries command answers and must never wait; it stays short because applying an event
  is synchronous and takes microseconds, and what the model keeps per tab is capped (below).
  Backpressure would mean the reader stops reading, which also stops the answers the waiting
  calls need.
- Waiting without polling: every event that changes the model calls
  `Notify::notify_waiters()`; a waiter enables its `Notified` before it looks at the model
  (`wait.rs`), so a change between the look and the wait is not missed. A waiter that needs
  time to pass (quiet window, deadline) says until when.
- One tool call at a time (`Inner.turn`, a FIFO `tokio::sync::Mutex`): `snapshot`, `find` and
  `extract` wait for a running `act`. Reason: an `act` moves focus, scroll and the active tab,
  and a read in the middle would describe a state no call asked for.
- The daemon runs each call in a task of its own and awaits it; when the client closes the
  connection the handler is dropped, a drop guard cancels the call's `Cancel` token, and the
  call ends in an orderly way (current step finishes, the rest are listed as not run).

Tab model:

- Tabs are page targets (`type: "page"`, no `subtype`). `browser_ui` and other kinds are
  resumed and ignored. Ids `t1`, `t2` in attach order; restored tabs get ids in the order
  Chromium announces them.
- A session is set up with all commands pipelined in one `join!`, the resume last and not
  waited for (see the `noopener` fact above): `Page.enable`, `Runtime.enable`, `Page.setLifecycleEventsEnabled`,
  `Network.enable {0,0,0}` (no buffers), `Runtime.addBinding`, the observer script
  (`Page.addScriptToEvaluateOnNewDocument {worldName, runImmediately}`),
  `Page.setInterceptFileChooserDialog`, `Target.setAutoAttach` (for out-of-process frames),
  `Page.getFrameTree`, `Runtime.runIfWaitingForDebugger`. The dispatcher subscribed before
  the browser was asked for anything, so the tab's first events are not missed.
- Documents are numbered by a driver-wide counter at commit; a ref is bound to that number,
  not to the loader id, so "is this ref's document still current" is one integer compare.
- A second session with a tab's target (the development endpoint's `Target.attachToTarget`)
  is ignored.

Snapshot:

- The capture cache has two questions. "Did an event say the DOM changed?" is the stamp
  (`Stamp {doc, dom, scroll, layout, input}`), kept by events and by the observer script.
  "Is the DOM really what the capture has?" is the fingerprint: a hash over the node, attribute,
  text and form-value columns of `DOMSnapshot.captureSnapshot` and over which nodes have a
  box (`capture::fingerprint`). A cached capture is used as it is within 300 ms of its last
  check and with an equal stamp; otherwise, when the stamp says the structure is unchanged, one
  layout snapshot per process is taken (far cheaper than the accessibility trees), and when
  its fingerprint matches, the capture is reused with the new geometry; else a full capture.
  Reason for the fingerprint: the observer cannot see into closed shadow roots, and a script
  that sets `input.value` fires no event (measured below). Reason for the 300 ms: a capture
  checked that recently is what a capture taken that much earlier would be.
- Refs are issued when a node is first written, not for the whole tree, so a viewport
  snapshot of a 12,000-element page issues about 20 refs. A node keeps its ref across captures
  (table keyed by document number and backendNodeId).
- Landmarks, forms, tables, dialogs, iframes, articles and regions get refs although they are
  not actionable: they are the scopes `extract` and `scroll` take.
- Text runs that only inline elements keep apart are joined; when two runs are drawn apart
  (a gap in the line or different lines, from the layout boxes) and neither has white space
  at the joint, a space is put between them ("무선 이어폰" + "9,900원").
- A `<label>` whose control already carries its text as the name is not written again, unless
  the label is part of a sentence ("배송 메모는 이 칸 ...").
- Nameless images are left out. A nameless control gets `hint=` from, in this order: `title`
  or `placeholder`; the `alt`, file name or `<use href>` of a picture inside it; an icon class
  (`icon-*`, `fa-*`, ...); its own `href` file name; for fields the text just before it (the
  cell in front of its cell); last its `id` or `name`.
- A capture whose document changes while it is taken is retaken, three attempts in all; the
  third is returned with a `[note]`.
- A page with an open JavaScript dialog answers no command, so a capture is raced against a
  dialog opening; with a dialog open the observation is the head lines only (the dialog is in
  the head).
- Continuation keeps the text of the last 8 cut outlines, 4 MiB together at most.
- Caps: 60,000 outline nodes per capture (then a `[note]`), 20,000 chars of text read for
  one editable element, depth 400, 50,000 refs (oldest forgotten first; a forgotten ref reads
  as stale), 512 requests in flight per tab, 64 navigation events per tab, 32 page events
  waiting for the next `act` result.

Actions (`element.rs`, `steps.rs`, `keys.rs`, `page.js`):

- A ref becomes a handle in the driver's own JavaScript world (`DOM.resolveNode` into the
  isolated world of the observer script); what a step asks about the element (shown,
  disabled, secret, what covers it) is answered by `page.js` there, one round trip per
  question. Input goes through the browser's input pipeline (`Input.dispatchMouseEvent`,
  `Input.dispatchKeyEvent`, `Input.insertText`), never through `element.click()`.
- A click: scroll the element into view, read its content quads, try the middle of the box
  first and then points towards its corners until the hit test says the click would reach the
  element or something inside it; `obscured` names what is in the way (role, name, and its ref
  when a snapshot gave it one), `not_visible` when it has no box.
- `fill` and `type` put text in with `Input.insertText`; Hangul and other composed text go
  through `Input.imeSetComposition` first so pages that listen for composition events see
  them. `type` sends keys for what a US keyboard has a key for and inserts the rest.
- `secret_field` is a hard rule in the driver, not a policy: `fill` and `type` into a field
  that takes a secret, and `press` of a key that writes (or pastes) while the focus is in one,
  are refused before anything is sent. The values of such fields are never written by
  `snapshot`, `find` or `extract`.
- Rebinding applies to every step of a call, the first included (decision A7): when a
  step's ref names an element that was replaced, or whose node now shows something else,
  and exactly one element with the same name and a compatible role exists, the step acts on
  that one and says `rebound e12 to e40`; else `stale_ref`.
- The tab the steps act on is brought to the front first (`Page.bringToFront`), once per
  change of tab: a hidden tab draws nothing, and input goes where a person watching sees it.
- `tab new` waits for the tab to be set up; `tab close` of the last tab leaves none, and the
  next call that names no tab may start with `tab new`.
- Page events (popup, dialog, download, file chooser) are kept, 32 at most, for the next
  `act` result; a popup's title is asked from the browser at the end of the call (2 s at most
  for it to load).

Barrier and wait (`settle.rs`, design §5.6 and §4.3):

- The barrier is one `Runtime.releaseObjectGroup` per session of the tab, sent with
  `Cdp::round_trip`, which returns a mark; the dispatcher records the marks it has passed, and
  the barrier is over when it has passed them all. The command does real work too: it frees
  the handles the step took. A page that a dialog holds answers nothing, so an open dialog
  ends the barrier.
- The wait reads the tab's navigation log from the event number noted before the action:
  asked-for and not yet committed holds the wait; a new document is waited for until `load`
  and 500 ms without activity; otherwise 300 ms without activity, 3 s at most (then
  `still busy`). Activity is: the agent's action, a request starting or ending, a DOM change
  the observer reports, a commit. A request older than 5 s is taken for a stream and no longer
  counts.
- Time limits: a step has `min(step timeout, what is left of the batch)`; only `wait`,
  `until` and an address that does not answer fail on time (`timeout`); everything else ends
  the wait with a receipt that says so.

`find` and `extract` (`find.rs`, `extract.rs`):

- Both answer from the tab's capture (all frames) and take a new one only when `snapshot`
  would. Nothing is stored for `extract` paging: each call renders the scope and cuts the page
  out, so pages join up only if the page did not change in between.
- `find` lists what a ref can name. Text matches the name, then a non-secret value, then the
  hint, case-insensitive with white space collapsed; a role must equal the outline's role
  (aliases: image→img, textfield/input/edit→textbox, select/dropdown→combobox, anchor/a→link).
  Exact-name matches come first, then page order. Context is the nearest heading before the
  element among its ancestors' children, else a named landmark or scope around it. Names over
  200 chars show an excerpt around the match; `FindMatch.name` is cut at 500 chars. Native
  select options are not listed (a `select` step picks them).
- `extract` defaults to `main` of the top document and falls back to the whole page when
  there is no `main` or it holds nothing of the kind asked. A ref no longer in the outline is
  `not_found`. Text mode leaves out controls and field values; headings are `# `, list items
  `- `, table rows `a | b | c`, links and `[image: alt]` inline. Links are the outline line
  plus ` -> URL` (1,000 chars of address at most). Form is the outline's field lines with the
  lines that give them context. A page starts exactly at `offset` and ends at the last line
  end that fits, or at `max_chars` when one line is longer.

Journal, cancel, restart (`nb-daemon`: `journal.rs`, `marks.rs`, `calls.rs`, `http/tools.rs`):

- Format: one append-only file per hour in `/data/journal`, named by the hour since the epoch
  (`498979.jsonl`), a JSON line per record: `{"t":"start","id","args","at"}` and
  `{"t":"result","id","args","at","body":<the response as sent>}`. `args` is FNV-1a (64 bit,
  hand-written, no dependency) over the arguments as the daemon serializes them. In memory:
  one entry per call (id, fingerprint, hour, where the body is); a replay reads the body back
  from the file. Reason for plain files: append and fsync are all the journal needs, and an
  embedded database would bring C code or a large dependency.
- The start record is written and `fdatasync`ed before `Driver::act` is called; if that fails
  the call is refused (`internal`, "nothing was done"). The result record is written without a
  sync: a result lost to a crash leaves a start without a result, which is answered with
  `browser_restarted` and never run again. That is the safe side of the one question the
  journal exists for.
- Writes are synchronous `std::fs` on the runtime's one thread. Measured cost of the start
  record (write + fdatasync, 323 calls in the dev container on the podman machine's disk):
  median 1.75 ms, p90 2.5 ms, max 7.3 ms. A blocking thread pool for that would cost more
  than it saves; the debug log line "the call's start is in the journal" carries the time, so
  a slow disk can be seen (`BUDEUL_BROWSER_LOG=info,budeul_browserd=debug`).
- Retention: a file is removed when it is more than 24 hours older than the hour being
  written (so a result answers for 24 to 25 hours), at start and at every change of hour. Cap:
  256 MiB for all files, oldest hours removed first, the hour being written never. A line that
  is not a record (cut off by a kill) is passed over and logged; the file is ended with a line
  break before the next record. A clock that goes back keeps writing to the newest file.
- Who owns the writes: the task that runs the call, not the HTTP handler. So a call whose
  client went away still ends in a journaled result (`cancelled`).
- `counters.json` in the same directory holds, for refs, snapshots and tabs, a mark above
  every number that left the daemon. The driver starts from the marks; before a response is
  sent the daemon moves a mark a block ahead (1,024 refs, 256 snapshots, 8 tabs) if the call
  used numbers past it, with write-to-temp, fdatasync, rename, fsync of the directory. Most
  calls write nothing (only a page not seen before uses refs). If the file cannot be written
  the response is withheld (`internal`): a ref the daemon cannot promise to keep unique does
  not leave. A file that is not what the daemon writes stops the daemon at start with a
  message that says to remove it; guessing could hand out a ref twice.
- `POST /v1/cancel` cancels through a list of every running call (`calls.rs`), `act` or not,
  running or waiting for its turn.
- Chromium going away: `Driver::detach` ends the call that has the browser (its `Cancel`
  carries a reason: the caller, or the browser), every wait of it ends, and whatever the step
  made of the vanishing tab is reported as `browser_restarted`. A call that arrives while no
  browser is attached waits up to 15 s for one.

## Deviations from the design

- §4.8 "every call has a journaled result": only `act` is journaled. `snapshot`, `find` and
  `extract` change nothing, so running them again is safe, and their journaled answer would be
  an old page with refs that may be gone, at about 1 to 60 KB of disk per call. The journal's
  purpose (StoneTread may retry an `act` whose result it lost) is met. `request_help` (M2)
  should be journaled like `act`.
- §5.3 says the DOM-change counter needs only the observer script. On Chromium 156
  `Runtime.addBinding {executionContextName}` does not reach the isolated world of a later
  document unless `Runtime.enable` is on for the session (measured: with only `addBinding` and
  the world script, `typeof __budeulBrowserChanged` in the world was `undefined`, n=1; with
  `Runtime.enable` the reports arrive). So every session has `Runtime.enable`. Side effect:
  the driver also gets `Runtime.executionContextCreated` and takes the world's context id from
  it instead of calling `Page.createIsolatedWorld` per frame.
- §5.3's cache stamp (document ids, DOM-change counter, scroll position) is not enough by
  itself; see the fingerprint under "Snapshot".
- §5.6 assumes the page can be asked while a navigation is under way. Chromium 156 holds the
  commands of a frame whose navigation waits for its response (see "Facts"), so: the driver
  never sends a page command to a tab whose top frame is pending (it waits for the model to
  say the navigation ended), a navigation step that times out stops the load, and a read of
  such a tab says so instead of hanging. Out-of-process frames that are pending are left out
  of a capture (their `iframe` line stays, empty).
- §8.6's URL setting: `BUDEUL_BROWSER_ALLOW_LOOPBACK` instead of `ALLOW_PRIVATE` (coordinator
  decision; private ranges are never opened).

## Measurements (2026-12-04)

Method: the dev container (`localhost/budeul-browser:dev`, release build, Chromium
156.0.8078.114, podman machine on macOS/arm64), the fixture site inside it, one client on the
host over a kept-alive HTTP connection to 127.0.0.1:17310
(`/private/tmp/claude-501/s/554881358648/scratchpad/devfix/measure.py`). Times are the
client's round trip unless they say `elapsed_ms` (the daemon's own clock, from the response).
n=20 per row; median (min to p90). Floor: `GET /healthz` 0.3 ms (n=50). Local numbers on a
local page: they show the driver's own cost, not what a site on the internet costs.

Snapshot latency. "Cold" is the first snapshot after a `goto` (full capture). "Cached" is a
second one within 300 ms (nothing asked of the browser). "Checked" is one after 450 ms (one
layout snapshot per process, fingerprint equal, capture reused).

| page (outline) | mode | cold ms | cached ms | checked ms |
| --- | --- | --- | --- | --- |
| form-post (about 1,000 chars) | viewport | 11.4 (3.7-13.4) | 1.0 (0.4-1.1) | 6.4 (2.1-8.0) |
| form-post | interactive | 11.5 (3.9-12.5) | 1.0 (0.4-1.1) | 6.6 (2.4-7.3) |
| form-post | full | 11.6 (5.8-12.5) | 1.0 (0.6-1.1) | 6.4 (2.5-7.5) |
| long-page (about 12,000 elements; viewport 1,816 chars, others cut at 20,000) | viewport | 378 (348-400) | 0.5 (0.5-0.6) | 107 (92-111) |
| long-page | interactive | 386 (357-401) | 1.3 (1.2-1.4) | 110 (80-112) |
| long-page | full | 388 (363-396) | 1.5 (1.4-1.6) | 109 (85-113) |
| frame-cross-origin (one out-of-process frame) | viewport | 8.2 (2.8-9.2) | 1.0 (0.4-1.3) | 5.0 (2.7-6.4) |
| frame-cross-origin | interactive | 6.6 (2.8-9.1) | 0.8 (0.4-1.2) | 4.9 (1.7-6.3) |
| frame-cross-origin | full | 8.8 (3.4-9.6) | 1.1 (0.5-1.2) | 5.2 (1.8-7.3) |

The mode hardly matters: the capture is the cost, and the capture is Chromium's. On long-page
raw CDP through the dev endpoint gave `Accessibility.getFullAXTree` 390 ms and
`DOMSnapshot.captureSnapshot` 91.5 ms (medians, n=7), which is the cold and the checked row.
`find` and `extract text` on long-page with a cached capture: 0.7 ms and 0.6 ms (n=20).

`act` beyond the page's own time (`elapsed_ms`, n=20, median):

| call | elapsed | the wait (`settled after`) | elapsed minus the wait |
| --- | --- | --- | --- |
| click a checkbox, no navigation, observe none | 315 | 307 | 7.5 |
| the same, observe viewport | 324 | 309.5 | 15 |
| click a link to index.html, observe none | 528 | 522.5 | 5.5 |
| the same, observe viewport | 541 | 522 | 19 |

The wait is the design's quiet window (300 ms, or 500 ms after `load`) plus the page: the
destination's own `loadEventEnd` was 13.9 ms, and the wait ended 8 ms (4.4 to 14.5) after
load + 500 ms. So the driver adds about 5 to 8 ms around the action (finding the element,
scrolling, the hit test, the mouse events, the barrier), and 8 to 14 ms for the observation
of a small page. The client's round trip was 4.6 ms (3.0 to 5.4) longer than `elapsed_ms`:
HTTP, the journal's two records (the synced one 1.75 ms median) and the port forward.

Daemon memory (`/proc/<pid>/status`): VmRSS 3.3 MB right after start; 8.7 MB after the
measurement run (about 1,000 tool calls, 60 full captures of long-page among them), with a peak
(VmHWM) of 53.6 MB reached during the long-page captures. After the e2e suite on a fresh
container (70 cases, 215 s): VmRSS 3.7 MB, peak 42.6 MB; the journal held 1.0 MB.

Bounds on memory per tab: one capture (60,000 outline nodes at most, 20,000 chars of text per
editable element, depth 400), 512 requests in flight, 64 navigation events; driver-wide:
50,000 refs (oldest forgotten first), the text of the last 8 cut outlines (4 MiB together), 32
page events waiting for the next `act`, 64 round-trip marks. The journal keeps one small entry
per `act` of the last 24 to 25 hours in memory and at most 256 MiB on disk.

## Measured for the decisions list (decisions-after-m0.md)

- 11, `aria-modal`: Chromium 156 does not prune. With the `aria-modal="true"` dialog of
  covered-modal.html open, the accessibility tree still holds `main` and its buttons
  (testdata/pages/covered-modal.viewport.txt, n=1 recording).

## For M2

- The seams are `nb_driver::Policy` (`policy.rs`), given to `Driver::new`; M1 passes
  `AgentOnly`.
  - `control()`: who drives; every observation's `[view]` line says it.
  - `admit(tool)`: asked once at the start of every tool call, after the call got its turn and
    before it touches the browser; an error (`human_in_control`, `paused`) ends the call.
  - `before_step(&StepSite)`: asked before each step that changes something (every step but
    `hover`, `scroll`, `wait`, and `focus`/`close` of `tab`), after the target was found and
    checked and before any input is sent. `StepSite` has the step's number and text, the
    page's origin, address and title, the target's role, name and text, the name of the form
    it is in, and the call's `approval` token. `Refused { error, facts }` stops the batch at
    that step; `facts` (boxed `StepFacts`, with the category and approval id the guard adds)
    go into `StepOutcome.approval`.
  - For `press` and `type` without a ref the target given to the guard is the element with
    the focus. The `dialog` step is guarded too (accepting a `confirm` can be the purchase).
- Since R1 (decision A5) the guard is asked before every step with facts read from the live
  page in the step's own round trip (role and name compared with the ref's, text and form
  from the same call), again for each Enter inside a `type`, for `tab new` with no tab open,
  and for a `dialog` step with the dialog's kind and message; `Policy::admit` is asked
  before every step and before the final observation, and a refusal there ends the batch
  without an observation.
- `request_help` is not routed. When it is, journal it like `act` (`calls.rs` `begin` and
  `finish` take any tool's bytes; only `http/tools.rs` decides which tools go through them).
- `POST /v1/cancel` exists; the other control routes do not.
- The journal stores responses as sent and a fingerprint of the arguments, never the
  arguments (D1). An `act` response repeats its steps with their text cut to 40 characters,
  and `<hidden>` for a step that failed or never ran, so the first 40 characters of text an
  agent typed with a step that ran are on the volume for a day. Treat `/data/journal` like
  the profile.

## Known gaps and open problems

- Ref numbers only grow, and every new document gets new ones: on pages with thousands of
  links, `interactive` and `full` snapshots use thousands per navigation (after the
  measurement run the counter stood at about 223,000). The number is in every line, so long
  sessions pay a few more tokens per line. A per-document or per-tab numbering would change
  the contract; not done.
- `selects::hover_opens_a_menu_whose_links_then_appear` fails (fixture race, see above).
- Not verified: the journal under a real power loss (only kill -9 of the container, where the
  page cache survives); the 256 MiB cap and the 24 h retention on a real volume (unit tests
  only, with a small cap and a clock given by the test); retention while the daemon runs for
  days; a volume that is full; more than one caller at a time beyond the e2e cases; anything
  on public sites (the QA task set is the harness side's); `dev/e2e.sh` itself with its own
  container (I ran the same cases through my own script).
- The observer does not see mutations inside closed shadow roots or scrolls inside shadow
  trees; the fingerprint catches the first at the next check, and a scroll inside a shadow tree
  only moves boxes, which every check reads anew.
- `layout::placement_inside` assumes an iframe's border is the same on all sides.
- A frame in a process of its own that is on its way elsewhere is left out of a capture and
  its `iframe` line says `[still loading]` (C3). A frame that was just put into the page and
  whose server has not answered is still in its parent's process with an empty document on
  Chromium 156: it is read, as an `iframe` line with nothing under it and no note.
- The first snapshot of a very large page costs what Chromium's accessibility tree costs
  (about 0.4 s for 12,000 elements); the driver has no cheaper path for it.
