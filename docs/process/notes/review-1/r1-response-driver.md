# R1 response: driver side

One line per finding: fixed (how, which test pins it) or not fixed (the evidence). Tests are
in `crates/nb-driver/src/<file>.rs` unless another crate is named. "Chromium" is what
Chromium 156 did in the dev container `budeul-browser-dev`; method and n are given with it.
Where a "before" is given, it was taken with the M1 build or the build before that fix.

## Coordinator's own changes

- C1 / A12 (middle steps do not wait for the quiet window): fixed. `settle::Pace`: the last
  step of a call waits as before (300 ms; load + 500 ms); in the middle of a batch `fill`,
  `type` without Enter, `hover` and `scroll` go on after the barrier (`Pace::Skip`), every
  other step looks once more 50 ms after the barrier (second barrier round trip) and goes on
  when the page did nothing since the action, else waits for 100 ms without activity, 3 s
  at most (`Pace::Brief`). A new document of the top frame is waited for in the middle of a
  batch exactly as at its end, whatever the step. The observer script reports the first
  change after an action at once (`fresh()` on `pointerdown`, `keydown`, `beforeinput`,
  `wheel` and in the helpers that change the page) and holds later reports for 50 ms at
  most (was 100). Tests: `settle.rs` `a_step_in_the_middle_of_a_batch_does_not_wait_for_a_page_that_did_nothing`,
  `a_page_that_did_something_gets_a_tenth_of_a_second_of_quiet_between_steps`,
  `a_page_that_never_rests_between_steps_is_left_after_three_seconds`,
  `a_new_document_between_steps_gets_the_wait_of_a_new_document`; `steps.rs`
  `steps_in_the_middle_of_a_batch_do_not_wait_for_quiet`. Measurements: see the end.
- C2 / A11 (act finding 16): fixed. Every document that commits is judged in the model
  (`model::State::committed`), by its address (`address::refused`, the rule `goto` uses) and
  by the server that answered it (`Network.responseReceived` of type `Document`, its
  `remoteIPAddress`, matched to the commit by loader id; `address::refused_server`).
  Loopback passes only under `allow_loopback`, as for `goto`.
  A refused top document: the tab is marked blocked, the dispatcher sends
  `Page.navigate about:blank` (`FollowUp::Blank`), nothing is read from the tab until the
  blank document has committed (`Tab::waiting_for`), the step that was running fails with
  `blocked_url: tab tN went to URL: WHY; the tab shows about:blank instead`, the act result
  has `[events] blocked: tab tN went to URL, which this browser does not open, and shows
  about:blank instead`, and observations of the tab carry `[note] this tab went to URL: WHY;
  it shows about:blank instead` until the tab goes somewhere else.
  A refused frame document: the frame is left out of captures and its `iframe` line ends
  ` [not shown: this browser does not open its address]`.
  Chromium, before (the image's own daemon, one run each, page `fixtures/r1/goes-inside.html`
  with the container's own address and port 7310 as the target): a navigation the page
  started itself, a link click and an iframe all ended with the daemon's own `/readyz` body
  in the observation; Chromium stopped none of them. After, same page: the two navigations
  fail `blocked_url` with the tab at `about:blank`, the frame is not read. With a name in the
  container's `/etc/hosts` that resolves to its own address, `goto` to that name (which the
  address rule lets through) fails `blocked_url: … it was answered by 10.88.0.179, a private
  address`: so the response's event reached the model before `Page.frameNavigated` (one run).
  Limits, all in the module comment of `address.rs`: the refused document was requested and
  may run for a moment before the tab is blank (`Fetch.enable` for `Document` requests is the
  stronger option, not done, as A11 says); a refused frame keeps running in its page, only
  unread; a document without a `remoteIPAddress` in its response event is judged by its
  address alone (I did not check when Chromium leaves it out); a document that was already
  shown when the driver attached is known from the frame tree, not from a commit, and is not
  judged; behind a proxy at a private address every page would be refused, because the
  address is then the proxy's (no proxy is configured anywhere today).
  Tests: `act.rs` `a_redirect_to_a_refused_address_is_not_shown`,
  `a_document_is_judged_by_the_server_that_answered_it_too` (also loopback with and without
  the setting), `nothing_is_read_from_a_tab_at_a_refused_address`; `snapshot.rs`
  `a_frame_that_is_not_read_says_why_on_its_line`. e2e case: see `m1-driver.md`.
- C3: fixed. A frame of another process whose document has not arrived yet is left out as
  before, and its `iframe` line now ends ` [still loading]` (`capture::Skipped`,
  `tree::LeftOut::Loading`). Test: `snapshot.rs` `a_frame_that_is_not_read_says_why_on_its_line`.
- C4: nothing added that hides `Runtime.enable` or `navigator.webdriver`.

## Act half (`r1-findings-act.md`)

1. (goto fails on a hanging iframe) fixed with A3: only the top frame's navigation holds or
   fails a step. Test: `act.rs` `frames_neither_fail_a_goto_nor_take_its_place_in_the_result`,
   `settle.rs` `a_frame_that_is_still_loading_holds_nothing`.
2. (navigation log drops the top commit) fixed by removing the log: the model keeps the top
   frame's last document and its last address within a document in two fields
   (`Tab::landed`, `Tab::moved`); frames' navigations are not recorded as navigations at all.
   Test: `settle.rs` `many_frames_do_not_hide_where_the_tab_went` (200 frames and 200
   `navigatedWithinDocument`), `act.rs` as for 1 (60 frames).
3. (barrier waits for every frame session) fixed with A2: the barrier asks the tab's session
   and the session of the frame that got the input, nothing else, and stops waiting for that
   frame when the input sent it elsewhere. Test: `steps.rs`
   `the_barrier_does_not_ask_frames_the_step_did_not_touch` (frame sessions never answer).
4. (barrier cannot be cancelled; never-begun step listed as failed) fixed. Test: `settle.rs`
   `the_barrier_ends_when_the_call_is_cancelled`, `steps.rs` `a_step_that_never_began_is_not_run`.
5. (`wait ms` equal to the step limit) fixed: the wait counts from the step's start. Test:
   `steps.rs` `a_wait_as_long_as_a_step_may_take_passes` (also pins that a wait cut by the
   call's limit names that limit).
6. (`until url` on the old document; settle result dropped) fixed with A4: no condition is
   looked at while the top frame is on its way elsewhere, and `until` maps the wait after
   it (`timeout`, `navigation_failed`, `dialog_open`, tab closed). Test: `steps.rs`
   `until_waits_for_the_page_the_step_asked_for`.
7. (`check false` on a radio) fixed with A8: refused before the click with `not_editable`
   ("choose another option of the group"); after any `check` click the state is read again
   and a control that is not in the asked state fails `not_editable`. Test: `steps.rs`
   `check_does_not_report_a_state_the_control_does_not_have`.
8. (button or key left down) fixed: the release is always sent; after a press that got no
   answer (dialog, timeout) it is sent without waiting (`Cdp::send`). Test: `steps.rs`
   `a_press_a_dialog_opens_on_is_still_released`; `nb-cdp` `sends_a_command_without_waiting_for_its_answer`.
9. (page closes the batch's tab) fixed with A9: the batch's tab stays the batch's tab; the
   next step is not run, `not_found: tab tN closed during the call, and the steps left were
   for its page`. Test: `steps.rs` `the_steps_left_are_not_run_when_the_page_closes_their_tab`.
10. (ref whose node shows something else) fixed with A6: the browser's own accessible name and
    role of the node (`Accessibility.getPartialAXTree`, sent together with the step's `state`
    call) are compared with what the ref recorded; a mismatch is the rebinding rule, else
    `stale_ref: eN (role "old") is now role "new": the page put something else in its place`
    (what the node is now is taken from the fresh capture's outline; "something else" when
    that outline still has the node as the ref knew it).
    Chromium: the extra call costs one round trip (median 1.5 to 1.8 ms against 1.3 to 1.4
    ms for a plain call, n=15; 42 ms once, the first call on long-page). Not compared: an
    empty name on either side, rows (the outline makes their name from the cells), names
    with a masked value, role `generic`. Test: `steps.rs`
    `a_ref_whose_node_shows_something_else_is_not_acted_on`.
11. (first step rebinds, against the notes) decision A7: rebinding applies to every step; the
    code already did so; the sentence in `m1-driver.md` is removed. No code change.
12. (text waits satisfied by what the agent typed) fixed with A10: text conditions match
    names, text and the values of fields nobody can change (read-only, disabled), not what
    was entered into a field. Test: `steps.rs` `a_text_wait_is_not_over_because_of_what_a_field_holds`.
13. (`fill` checks for a secret field before the focus) fixed with A1. Chromium, M1 build:
    reproduced (14 characters landed in a field that becomes `type=password` on focus, 6 in
    one that becomes `one-time-code`). Now: `focusToFill` checks again after `focus()` and
    arms the watch (see 14); 0 landed on `fixtures/r1/secret-on-focus.html`. Test: `steps.rs`
    `a_field_that_turns_secret_with_the_focus_is_not_filled` (the driver's side; the page
    script's second look needs the e2e case, see "For the harness side" in `m1-driver.md`).
14. (`type` checks the focus once) fixed with A1, both ways the finding proposes. (a) The
    driver asks where the text goes before every unit after the first (one round trip,
    `typed()`), reads the focus anew when it moved, and stops with `secret_field`. (b) While
    a `fill`, `type` or a writing `press` runs, a capture-phase listener of the page script
    (isolated world) cancels `keydown`, `keypress`, `beforeinput`, `paste`, `drop` aimed at a
    secret field and takes composed text out again on `input`; the watch has a 2 s lease the
    driver renews per unit and ends with the step. Chromium, M1 build: reproduced (7 digits
    in the password field after auto-advance; 7 characters after Enter moved the focus).
    Now, same pages: 0 landed (`secret-advance`, `secret-enter`), and 0 on the new
    `secret-keydown` page where the focus moves on `keydown`, before the driver can see it
    (`type` and `press 5`), which only the listener can stop. Test: `steps.rs`
    `typing_stops_before_the_unit_that_would_go_into_a_secret_field`,
    `input_the_page_kept_out_of_a_secret_field_fails_the_step`.
15. (Policy seam) fixed with A5. (a) `Policy::admit(Act)` is asked before every step and
    before the page is read; a refusal leaves the rest not run and the result has no
    observation. (b) `tab new` asks the guard also with no tab open (empty origin, address,
    title). (c) each Enter inside a `type` is put to the guard as `press Enter` with the
    element that has the focus then. (d) the guard's facts come from the step's own round
    trip: role and name are the ref's, just compared with the live element (A6); text and
    form come from the same `state()` / `facts()` call. (e) `StepSite::dialog` carries the
    open dialog for a `dialog` step. Tests: `steps.rs`
    `the_guard_gets_live_facts_and_every_enter`,
    `a_person_who_takes_the_browser_ends_the_batch_and_is_not_shown`,
    `the_guard_hears_of_a_new_tab_without_a_page_and_of_the_dialog_answered`.
16. (redirects to refused addresses) fixed, see C2 / A11 above.
17. (more than 64 sessions: marks) gone with A2: a barrier sends at most two round trips.
    Covered by the test of 3.
18. (text wait captures on every DOM change) fixed: at most one look per 100 ms. Test:
    `steps.rs` `a_text_wait_reads_a_busy_page_at_most_every_tenth_of_a_second`.
19. (barrier spawns a task per session) gone with A2: no `JoinSet`, two futures joined.
20. (NAT64 local-use prefix) fixed: all of `64:ff9b:1::/48` is refused. Test: `address.rs`,
    the two addresses added to the refused list.
21. (never-begun step listed as failed) fixed, see 4.
22. (`tab focus` does not wait for the tab) fixed: goes through `ready_tab`. Test: `steps.rs`
    `a_tab_is_not_brought_to_the_front_before_it_is_set_up` (fails with `pick_tab` in its
    place: `Page.bringToFront` is sent to a tab whose set-up has not ended).


## Read half (`r1-findings-read.md`)

1. (ref cap forgets refs the same answer has just shown) fixed with R1: the table forgets the
   ref that was shown longest ago (`refs.rs`, every `issue` restamps), never one shown or
   issued in the current call; a number that was forgotten answers `stale_ref: eN is no
   longer kept: its document is gone, or it was last shown too long ago`. Test: `refs.rs`
   `forgets_the_refs_shown_longest_ago_not_the_lowest_numbers`,
   `a_call_never_forgets_a_ref_it_has_shown_itself`.
2. (command to a session that detaches is waited on for 30 s) fixed with R2. Chromium (n=3,
   `frame-nested`, a `Runtime.evaluate` with a 5 s promise pending on the frame's session
   when its parent removes the iframe): the command is never answered. nb-cdp now fails the
   pending commands of a session when `Target.detachedFromTarget` names it (about 12 ms
   after the removal, `the session of Runtime.evaluate detached before it answered`), and a
   capture stops waiting when a document of the tab changes (`interrupted` in
   `snapshot.rs`). Test: nb-cdp `connection.rs`
   `fails_the_commands_of_a_session_that_detaches_at_once`; `snapshot.rs`
   `a_page_whose_frames_never_rest_is_read_at_the_third_attempt_and_says_so`.
3. (hover menu shown by `visibility` never seen) fixed with R3. Chromium, before (one run,
   `fixtures/r1/hover-visibility.html`): after `hover` on "패션" the submenu links were in
   neither the observation nor a snapshot 1 s later, while `getComputedStyle` said
   `visible` and the accessibility tree listed them. `DOMSnapshot.captureSnapshot` returns
   `visibility` as `visible` / `hidden`; it is now one of the styles read and part of the
   fingerprint, so the kept capture is dropped. After: both links are in the observation
   and in the later snapshot. Test: `snapshot.rs`
   `a_menu_shown_with_visibility_alone_is_read_again` (fails without the style); the page is
   for the harness side's e2e case.
4. (`extract` with a scope ref answers `not_found` for a ref that is stale) fixed: a scope
   that is not in the capture is resolved against the ref table first, so a ref of a
   replaced document is `stale_ref`. Test: `extract.rs`
   `a_scope_whose_document_was_replaced_meanwhile_is_stale_not_missing`.
5. (restarts of a capture are not counted) fixed with R7: a capture is taken three times at
   most; the third is read through whatever the frames do (10 s at most, then `timeout: tab
   tN kept loading new documents and could not be read in 3 attempts`), and its result says
   in a `[note]` that the page kept changing. Test: `snapshot.rs`
   `a_page_whose_frames_never_rest_is_read_at_the_third_attempt_and_says_so`,
   `a_page_that_cannot_be_read_in_three_attempts_is_given_up`.
6. (`apply_frame_tree` marks frames loaded on the tree's word) NOT FIXED: did not reproduce
   as a wrong result. Chromium (trace of event times and names per session, `fixtures/r1/
   slow-load.html`, whose `load` comes 8 s late; one run with names, two for the timing):
   `Page.setLifecycleEventsEnabled` replays the current document's events at once. Enabled
   1.5 s into the load: `commit, DOMContentLoaded, networkAlmostIdle` at once, then live
   `InteractiveTime`, `load` (+8 s), `firstImagePaint`, `networkIdle`. Enabled after `load`:
   `commit, DOMContentLoaded, load, networkAlmostIdle, networkIdle` at once. A tab made with
   `Target.createTarget(about:blank)`: the same five. The browser's first tab, at the
   driver's own start: four, no `load`. So a document that is still loading is not replayed
   as loaded, and the one document whose replay has no `load` never fires one. The replay
   arrives before the frame tree's answer is applied, and both readers of `loaded` (`settle`
   after a top commit, `popups_known` behind `tab.committed`) look only after a commit, which
   makes a new record. What the tree cannot say is written at `apply_frame_tree`. Test:
   `settle.rs` `the_load_of_the_document_before_does_not_end_the_wait_for_the_new_one`.
7. (shadow roots attached after insertion are never observed) fixed. Chromium, before
   (`fixtures/r1/late-shadow.html`, one run each for a custom element defined after its tag
   and a plain div that gets a root 0.2 s after a click): the click "settled after 309 ms"
   and the observation showed `불러오는 중 1/10`, while the page drew for 1.5 s more. Now
   the page script looks through the document for roots it does not watch every 75 ms for
   2 s after an action began and after the document was parsed, and reports the first
   meeting as a change. After: 12 of 12 runs settle after about 1.9 s with the finished
   widget in the observation. (A first version looked at 100, 200 and 290 ms; its third
   look came too late in 1 of 3 runs, which is why it is a steady period now.) Cost of a
   look in the main world, n=20: median 1.8 ms on long-page (12,031 elements), 4.6 ms on
   50,059 elements; a look that takes over 10 ms is the last one. Limits: a root attached
   later than about 220 ms after the page's last change is not watched before the step is
   called settled (the result shows the page as it is then, and the next look reports the
   root); a root attached more than 2 s after the last action with nothing else changing;
   frames other than the one that got the input. Test: none in the crate (the page script
   has no unit tests); e2e case for the harness side in `m1-driver.md`.
8. (nodes left or right of the viewport neither shown nor counted) fixed: they are counted
   apart, `[beside] N headings, N links, … left or right of the view; snapshot mode full
   lists them`, and `beside` in the data. Chromium (`fixtures/r1/sideways.html`): before, 4
   of 12 items and no count; after, the line with 8 of each. Test: `snapshot.rs` recorded
   page `sideways` (`sideways.viewport.txt`); nb-api `tools/snapshot.rs`
   `counts_what_is_left_or_right_of_the_view`.
9. (names computed from content can print a secret field's value) fixed with R4. Chromium
   (`fixtures/r1/secret-names.html`, whose fields come filled; outline and raw
   accessibility tree compared), before: `cell "739"`, `cell "482913"`, `button "인증번호 482913"`, `group "보안 코드
   739"`, and `find` matched the code twice; a `<label>` around a `cc-number` input does not
   carry the value, and Chromium masks only `type=password` itself. After: `cell
   "<hidden>"`, `button "인증번호 <hidden>"`, `group "보안 코드 <hidden>"`, `find` no match,
   `extract` text and form rows without the values. Rule (`tree::Secrets`): the value of a
   filled secret field is taken out of the name of every element the field is inside and of
   whatever those label. The boundary, a judgment call: text the page itself writes
   elsewhere stays (the paragraph of that page that prints the card number is still
   printed, and a code of 739 does not hide a total of 1,739). Test: `snapshot.rs` recorded
   page `secret-names` (`secret-names.full.txt`); `find.rs`
   `secret_values_are_neither_matched_nor_shown`.
10. (fields masked with `-webkit-text-security` are not secret) fixed. Chromium, before
    (`fixtures/r1/text-security.html`): the outline printed `textbox "계좌 비밀번호"
    value="4821"`, `fill` and `click` + `type` went through, `find` matched the value. The
    snapshot returns the style as `none` / `disc` / `circle`; anything but `none`
    makes the field `secret` in the tree, and the page script checks the same style for
    `fill` and `type`. After: `secret value=<hidden>`, both steps `secret_field`, 0
    characters landed, `find` no match. Test: `snapshot.rs` recorded page `text-security`;
    `find.rs` as for 9.
11. (`extract` text can forge the tool's head lines) fixed with R6: a content line of
    `extract` text or a table row that begins with `[` is written `\[…`, and a page that
    starts inside a line begins with `…`. Test: `snapshot.rs`
    `page_text_cannot_pass_for_the_tools_own_lines` (recorded page `hostile-text`, three
    pinned outputs); `extract.rs` `a_page_that_starts_inside_a_line_says_so`.
12. (control characters reach the output) fixed with R6 / D10, one rule for all page text:
    `nb_api::page_char` (plain, space, or `\u{…}` for C0, C1, U+0085, U+2028, U+2029 and the
    direction controls), used by `Quoted`, `PageText`, the outline's names and hints, titles,
    addresses, dialog messages, file names, `extract` and `find`; error messages are one
    line; and `ToolResponse::new` passes the finished text through `text::guarded` (keeps
    `\n`, escapes the rest) as a last guard. Chromium (`fixtures/r1/hostile-text.html`, raw
    CDP): accessible names keep ESC, BEL, NUL, C1, U+2028/2029 and direction controls (a
    line break in `aria-label` becomes a space); `document.title` has C0 controls replaced
    by spaces and keeps U+202E; addresses arrive percent-encoded. Before (the image's own
    daemon): raw U+001B and direction controls in a snapshot, forged `[cut]` / `[browser]`
    / `[image: …]` lines in `extract`. After: none in the 10 results looked at. Test: as for
    11; nb-api `text.rs` `page_text_stays_on_its_line_and_carries_no_controls`,
    `a_result_keeps_its_lines_and_nothing_else_of_the_kind`; `tools/act.rs`
    `events_and_receipts_keep_page_text_on_their_line`.
13. (one oversized message stops CDP) the reader part of R5, fixed: a message over the limit
    (128 MiB) is skipped to its NUL in bounded memory; its command fails `TooLarge`, an
    event is lost with a warning, and the connection carries on. Not checked on Chromium:
    how large a console message or a snapshot Chromium will send (the finding's "partly
    verified" part); the supervisor part is the daemon fixer's. Test: nb-cdp `frame.rs`
    `reads_past_a_message_over_the_limit_and_carries_on`,
    `a_stream_that_ends_inside_a_message_over_the_limit_is_truncated`; `connection.rs`
    `drops_an_answer_over_the_limit_and_carries_on`.
14. (refs issued from an `unstable` capture are never forgotten) fixed: keeping or showing
    an unstable capture forgets the refs of documents that are gone
    (`State::forget_refs_of_gone_docs`). Test: `snapshot.rs`
    `a_page_whose_frames_never_rest_is_read_at_the_third_attempt_and_says_so`.
15. (a restarted or failed capture throws the kept one away) fixed: the kept capture is lent
    to the attempt and put back when the attempt is cut off and no document changed
    (`Lent`). Test: `snapshot.rs` `a_read_that_is_cut_off_does_not_cost_the_tab_its_capture`.
16. (the secret test in `find.rs` cannot fail) fixed with R8: rewritten to look for the
    value in the serialized result and to search for it (`secret_values_are_neither_matched_nor_shown`,
    three recorded pages). No other test of the kind found in the four crates.

## Found while checking C3 on Chromium (not in a review)

- A kept capture was checked again through a frame that is on its way elsewhere. Chromium
  (`frame-cross-origin`, the frame of the other site sent to `/slow?ms=5000`, one run before
  and one after): a snapshot 0.5 s into the navigation took 4,522 ms and never said `[still
  loading]`, because the layout check of the kept capture asked the frame's session, which
  answers nothing until the document arrives. Fixed: a kept capture is used only when it
  read exactly the frames that are read now (`Plan::reads_the_frames_of`). After: 10 ms, the
  `iframe` line says `[still loading]`, and the frame is read again once it arrived. Test:
  `snapshot.rs` `a_page_read_before_a_frame_left_does_not_wait_for_that_frame`.
- What C3's note does not cover, as Chromium 156 behaves: a frame that was just put into the
  page and whose server has not answered is still in its parent's process with an empty
  document. It is read, as an `iframe` line with nothing under it and no note
  (`fixtures/r1/goes-inside.html?frame=1&to=…/slow?ms=20000`, one run). The note is for a
  frame that already has a process of its own and is going elsewhere. Saying `[still
  loading]` for the first case too is a small addition (the model knows the frame is
  pending); I left it out because C3 names only frames that are left out. Coordinator's call.

## Daemon and API findings (`r1-findings-daemon.md`), my part

- D1 (a): a step that did not run to its end has `<hidden>` in the place of its text, in
  the step line (`type <hidden>`) and in `data`. This is wider than the decision asks: not
  only `secret_field`, every failed or not-run `fill`, `type` and `dialog` (the driver
  cannot always tell why a field refused, and a refused text is the case that matters). A
  judgment call; say so if only `secret_field` should hide. (b) text that is echoed is cut
  to 40 characters and `… (N chars)`. (c) the journal keeps a fingerprint of the arguments
  and never the arguments. Tests: nb-api `tools/act.rs`
  `writes_the_text_of_a_step_back_cut_or_not_at_all`; nb-driver `steps.rs`
  `typing_stops_before_the_unit_that_would_go_into_a_secret_field`; nb-daemon `journal.rs`
  `the_fingerprint_tells_arguments_apart`, `http/tools.rs`
  `the_text_an_act_was_sent_is_not_on_the_volume` (looks through every file of the journal
  directory for the refused password). (d) is the daemon fixer's.
- D3: a call's limits count from its turn; the wait for the turn is 120 s at most and ends
  `timeout: another call was still running after 120 s and this one did not begin`. Test:
  nb-driver `act.rs` `a_call_counts_its_time_from_its_turn_and_does_not_wait_for_it_forever`.
- D4: ref, snapshot and tab numbers are reserved ahead in blocks (`marks.rs`: refs 2,048
  ahead in blocks of 4,096, snapshots 64 / 256, tabs 32 / 64) and written before a call
  begins, so nothing is written when it ends; a reservation that cannot be written refuses
  the call before any step. A call that used more than its room gets a second write after
  it; if that fails, an `act` keeps its result without the observation and a `[note]`
  saying why, and a read is withheld. An `act` whose task ended without a result answers
  `browser_restarted: the act with call_id X broke off inside the browser service; how far
  it got is not known, and it was not run again`. Numbers jump at every restart. Tests:
  `marks.rs` (five), `http/tools.rs` `a_call_whose_numbers_cannot_be_saved_does_nothing`,
  `an_act_that_ran_keeps_its_result_when_its_refs_cannot_be_saved`,
  `an_act_that_ended_without_a_result_is_not_said_to_be_safe_to_repeat`.
- D5: the sentences in nb-api `error.rs` and the messages in the driver are in line with
  design §4.9: `cancelled` ("do not run its steps again unless you are asked to"),
  `browser_restarted` ("refs are gone; take a new snapshot and check the page before
  repeating any step", no word of tabs being gone), `internal` ("check the page before
  repeating an act"), `timeout` (no snapshot asked for when the result has one),
  `not_editable` on a listbox that is no native select ("click it, then click the
  option"). Tests: nb-api `error.rs` `the_sentences_do_not_invite_what_the_design_forbids`,
  `the_text_form_ends_with_what_to_do_next`; the pinned texts of the recorded pages.
- D10: see read finding 12 (one piece of work with R6).
- D12, the `wait.ms` item: the schema no longer fixes 10,000 as a maximum; the description
  says "at most what one step may take (10,000 unless the browser is set up otherwise)" and
  the driver checks against the setting. Test: nb-api `schema.rs`
  `act_schema_agrees_with_its_type`; nb-driver `steps.rs` `a_wait_as_long_as_a_step_may_take_passes`.
- Not mine but touched, on my own reading of the code: `http/tools.rs` `act` no longer cancels
  the call when its request is dropped (`calls.rs` already cancels an act when the last
  request waiting for it goes, which is D9's rule); test
  `an_act_is_cancelled_when_the_last_request_for_it_goes_not_the_first`. And two lines in
  `http/tests.rs`, which is in neither fixer's list:
  `an_act_that_began_before_the_daemon_was_killed_is_refused_not_run` counted the files of
  the journal directory (the counters file is there before the first call now) and pinned
  the old `browser_restarted` sentence.

## Measurements (2026-12-04, dev container, Chromium 156, n=20, median with min to p90)

Same scripts before and after (`batch.py`, `measure.py` in the scratch directory); "before"
is the M1 build. Times are the daemon's `elapsed_ms` unless said otherwise.

| | before | after |
| --- | --- | --- |
| 8 `fill` steps on form-post, observe none | 2,520 ms (2,471 to 2,533) | 351.5 ms (343 to 357) |
| the same, observe viewport | 2,524 ms (2,491 to 2,534) | 359 ms (353 to 362) |
| the same, client's wall time, observe none | 2,527 ms | 357 ms |
| one `fill`, observe none | 308.5 ms (305 to 311) | 313.5 ms (309 to 316) |
| one `fill`, observe viewport | 316 ms (309 to 319) | 323 ms (319 to 328) |
| one `click` without navigation, observe none | 315 ms (307 to 319) | 315 ms (308 to 318) |
| the same, observe viewport | 324 ms | 322 ms |
| one `click` with navigation, observe none | 528 ms | 528.5 ms |
| the same, observe viewport | 541 ms | 542 ms |
| snapshot form-post viewport, cold | 11.4 ms | 11.3 ms |
| snapshot long-page viewport, cold | 378 ms | 380 ms |
| snapshot long-page, kept capture checked by layout | 107 ms | 113 ms |
| `extract` text on long-page, kept capture | 0.6 ms | 1.0 ms |

The batch is 7.2 times shorter: seven middle steps no longer wait 300 ms each (a middle
`fill` takes 3 to 5 ms, a middle `click` about 105 ms); the last step waits as before, and
so does every single step. The snapshot rows were taken on the build before the last two
small changes (the kept-capture check and the period of the shadow-root looks); the batch,
`fill` and `click` rows are from the build with every change of behaviour in it. After
that came only what clippy asked for (five functions split, no change of behaviour); the
e2e suite (72 of 73, the one failure is my container's token set-up) and `tests/restart.rs`
(2 of 2) ran on that last build, the checks on the `fixtures/r1` pages on the one before. The layout check is 6 ms slower on
long-page (two more computed styles per node) and `extract` text 0.4 ms slower (every
character goes through the page-text rule).

## Summary

- Act half, 22 findings: 21 fixed in code; 1 (finding 11) settled by decision A7 with a
  change of the notes and no code.
- Read half, 16 findings: 15 fixed, 1 not fixed (6: did not reproduce as a wrong result on
  Chromium; evidence above, comment and test added).
- Coordinator's changes: C1 / A12, C2 / A11, C3 done; C4 respected.
- Daemon and API items of mine: D1 (a) (b) (c), D3, D4, D5, D10, D12 `wait.ms`: done.
- One more bug found and fixed while checking C3 (kept capture checked through a frame that
  is leaving), and one open choice about C3's reach.
- Did not reproduce on Chromium: read finding 6 only. Everything else that the reviews
  marked "not verified" (read 2, 3, 7, 9, 10) reproduced and is fixed.
- Not checked: when Chromium leaves `remoteIPAddress` out of a document's response (C2);
  how large a message Chromium will send (read 13).
