# M1 harness side: notes (harness implementer)

Owns: `crates/nb-fixture/`, `crates/nb-e2e/`, `crates/nb-cli/`, `dev/`, `image/`, `fixtures/`,
`AGENTS.md`. Read `docs/process/notes/m1/m1-driver.md` for the driver side.

## For the driver side: the fixture server (ready)

Binary `nodeul-browser-fixture` (crate `crates/nb-fixture`), static musl like the others. It
serves `fixtures/` exactly as `fixtures/README.md` says: ORIGIN_A `http://127.0.0.1:18080`,
ORIGIN_B `http://localhost:18081` (bound on 127.0.0.1 and [::1]), `{{ORIGIN_A}}`/`{{ORIGIN_B}}`
substituted in `.html`, `Cache-Control: no-store` on everything, all nine dynamic endpoints.
22 native unit tests (`cargo test -p nb-fixture`).

Run it inside your container (`nodeul-browser-dev`):

```sh
dev/run.sh --allow-loopback     # NODEUL_BROWSER_ALLOW_LOOPBACK=1, else goto refuses loopback
dev/fixture.sh                  # builds nb-fixture for the podman machine's arch, copies the
                                # binary and fixtures/ to /tmp/nodeul-browser-fixture/ in the
                                # container, (re)starts it as nobody, waits until both ports answer
dev/fixture.sh --no-build       # same with the binary already built
dev/fixture.sh --restart        # restart the copy in the container (after a container restart)
dev/fixture.sh --stop
dev/fixture.sh nodeul-browser-e2e   # any container name as the last argument
```

- Pages: `http://127.0.0.1:18080/index.html` etc. from the browser in the container. Not
  published to the host.
- Log: `/tmp/nodeul-browser-fixture.log` in the container, one line per request
  (`GET /slow?ms=1500 -> 200`, `GET /hangup -> hangup`).
- Edit `fixtures/*.html` and run `dev/fixture.sh --no-build` to copy the new pages in.
- By hand: `dev/build.sh --fixture` builds the daemon, the CLI and the fixture; the binary is
  `target/<musl target>/release/nodeul-browser-fixture`;
  `nodeul-browser-fixture --root <fixtures dir> [--port-a 18080] [--port-b 18081]`.
  `dev/image.sh` still copies only the daemon and the CLI into the product image.

## For the driver side: the CLI, MCP and the e2e harness

- `nodeul-browser` (crate `nb-cli`) has one subcommand per tool plus `cancel`, `info`,
  `health [--ready]` and `mcp`; flags, exit codes and examples are in `AGENTS.md`. Inside your
  container, tools as nobody: `podman exec --user 65534:65534 nodeul-browser-dev nodeul-browser
  act goto http://127.0.0.1:18080/`; `info` and `cancel` as the daemon's user (plain
  `podman exec`). It prints `text` unchanged; `--json` prints the whole answer.
- `dev/run.sh`, `dev/e2e.sh` and `dev/smoke.sh` give the daemon its tokens as podman secrets
  (`<container>-agent-token`, `<container>-control-token`) mounted at
  `/run/secrets/{agent,control}-token`, uid 1000, mode 0400, with
  `NODEUL_BROWSER_{AGENT,CONTROL}_TOKEN_FILE` pointing there; no token variable is set any
  more. If you run your own copy of `dev/run.sh`, it still uses `--env-file` until you take the
  new one.
- `dev/e2e.sh [--no-build] [NAME...]` runs `crates/nb-e2e` against its own container
  `nodeul-browser-e2e` (127.0.0.1:17312, volume `nodeul-browser-e2e-data`), always removed
  afterwards. It does not touch `nodeul-browser-dev`. NAME filters cases by substring, for
  example `dev/e2e.sh --no-build forms::` or `dev/e2e.sh --no-build secret`.
- What the harness relies on beyond nb-api's types (if one of these is wrong, tell me):
  - Role strings in `find`/`FindMatch.role` and the `role` filter: `textbox` (text, email, tel,
    password inputs, textarea, contenteditable `role=textbox`), `searchbox`, `combobox` (native
    `<select>` and `role=combobox`), `checkbox`, `button`, `link`, `option`, `region`, `table`.
  - `find {text}` matches controls by their accessible name; the harness picks the match whose
    `name` equals the text exactly.
  - `wait {text}` sees text inside iframes (same-process and out-of-process) and shadow roots,
    as the snapshot does; the harness's "page shows X" is an `act` with that one step.
  - Each case starts clean, whatever the case before left (R2, after the coordinator's first
    full run): `POST /v1/cancel {}` with the control token (it says on stderr when it
    cancelled something); then, until one tab is left, a `snapshot` of the active tab, and a
    `dialog dismiss` when its header shows a dialog, else `tab close` of that tab; then
    `tab new` with the case's page, and `tab close` of the one old tab from the new one. It
    relies on: a `snapshot` without `tab` reads the active tab and still answers (header and a
    note) for a tab waiting for a navigation's answer; closing the active tab makes another
    open tab active; `not_found` when no tab is open. Tab ids count up and are not reused.
  - `tab new` makes the new tab active; the act observation's header names it, and `tab close`
    from another tab returns an observation whose header counts the tabs left.
  - The act text shows each receipt by its `Display` (the busy-page case looks for
    `still busy`); the outline grammar of your notes (`hint="..."`, `clickable`,
    `secret value=<hidden>`, `[hidden: N above]`) is what the unnamed, secrets and scroll cases
    read.
  - A tool error during `act` is in `error` (and on the step); `text` contains the code and
    its next-step sentence.
  - `call_conflict` arrives as HTTP 200 `{ok:false, error:{code:"call_conflict"}}`, read as
    `ErrorCode::CallConflict` since nb-api has it; like every tool error, its text has the code
    and its next-step sentence.

## Progress

1. nb-fixture: done (2026-12-04). `dev/build.sh --fixture`, `dev/fixture.sh`,
   `dev/run.sh --allow-loopback` (was `--allow-private`), launcher functions in
   `dev/common.sh`. 22 unit tests.
2. CLI: done. `crates/nb-cli/src/{main,args,steps}.rs`, library `client`, `reply`, `mcp`.
3. MCP over stdio: done. `crates/nb-cli/src/mcp/`.
   Tests: `cargo test -p nb-cli` = 30 (13 library incl. 8 MCP sessions over in-memory pipes,
   3 step parsing, 14 binary tests against a fake daemon on Unix sockets and TCP, one of them
   a real `nodeul-browser mcp` session). The MCP set ran 40 times in a row without a failure.
4. nb-e2e and `dev/e2e.sh`: written. 55 cases in `tests/e2e/` (13 modules) and one in
   `tests/restart.rs`, all `#[ignore]`d for plain `cargo test`.
5. e2e against the driver's endpoints: done 2026-12-04 on M1 (see "e2e results" below).
6. R1 review (`docs/process/notes/review-1/r1-findings-harness.md`): worked through on 2026-12-04, one line per
   finding in `docs/process/notes/review-1/r1-response-harness.md`. Now 71 cases in 18 modules plus two in
   `tests/restart.rs`; `cargo test -p nb-cli` = 34, nb-fixture 22, nb-e2e library 1.
7. After the coordinator's first full run (2026-12-04): `Session::reset` closes down before
   it opens, the ninth-tab case closes its tabs, the hover menu page keeps the chosen status,
   new cases for a messy predecessor and a closed tab's ref, tighter timeout and journal
   checks, `dev/smoke.sh`'s new-tab check fails on unread tabs. 73 cases plus two in
   `tests/restart.rs`.

8. R1 fold-in (part 1 of the coordinator's M2 handoff, 2026-12-04), built and run from the m1
   checkpoint with my paths laid over it: the 15 pages of `fixtures/r1/` in the index, the
   README and the e2e suite; review cases that had none (a tab closed by its page, two dozen
   frames, a slow ad frame, dialogs on mousedown and keydown, redirects and links to a
   refused address); the wire changes of R1 (echo cut at 40 characters, `<hidden>`, "steps
   N-M not run", `[stopped]`, `[beside]`, `[still loading]`, escapes, error sentences,
   counters that jump at a restart, `wait.ms` bounded by the step limit only); the daemon
   fixer's checks (X display, sockets and modes as nobody, the children's environment in
   e2e and with env tokens in `dev/smoke.sh`, error bodies, half-sent requests, a stop with
   calls queued). 98 cases plus three in `tests/restart.rs`; results below.

## How the e2e run goes

`dev/e2e.sh`: `dev/build.sh --fixture`, `dev/image.sh --no-build`, remove any old
`nodeul-browser-e2e` and its volume, tokens into a mode-700 temp dir, `podman run` with
token secrets and `NODEUL_BROWSER_ALLOW_LOOPBACK=1`, `install_fixture` + `start_fixture`, wait for
`/readyz` 200 up to 60 s, then
`cargo test -p nb-e2e --test e2e -- --ignored --test-threads=1 --show-output [NAME...]` and,
without NAME, `--test restart`. On failure it prints the last 80 lines of the daemon's log and
40 of the fixture log. The trap removes the container, the volume, the secrets and the temp
dir.

Variables the harness reads: `NODEUL_BROWSER_E2E_URL` (`127.0.0.1:17312`),
`NODEUL_BROWSER_E2E_TOKENS` (the env file with `NODEUL_BROWSER_AGENT_TOKEN` and
`NODEUL_BROWSER_CONTROL_TOKEN`), `NODEUL_BROWSER_E2E_CONTAINER` (for the restart case).
Without them a case fails at once and says to use `dev/e2e.sh`.

Plumbing check, 2026-12-04 02:46, on the daemon as of then (M0 routes plus `/readyz`), built
from a copy of the checkout without the half-written nb-driver and imaged under a throwaway tag
(`localhost/nodeul-browser-e2e-scratch:dev`, removed afterwards): build, image, container,
fixture install and start, `/readyz` wait, token files all worked;
`api::the_agent_token_reaches_the_tools_only` passed (403 for agent on `/v1/info` and
`/v1/cancel`, 401 without or with a wrong token, `/healthz` and `/readyz` 200 without one);
`api::cancel_stops_a_call_while_it_waits` failed as expected (`/v1/tools/snapshot` 404).

## e2e results (step 5), 2026-12-04

On the driver's M1 tree, image `localhost/nodeul-browser:dev` 43e1589c8733,
`dev/e2e.sh --no-build`, on the podman machine of this Mac.

- Before (the coordinator's run): 42 pass, then `popups::a_ninth_tab_is_refused` left eight
  tabs and every later case, both restart cases included, failed with `tab_limit` in
  `Session::reset`, which opened its new tab before closing the old ones.
- Harness fixes, then four full runs: every case passes in every run, 4/4. Runs 1-3 had
  72 + 2 cases, ~245 s + ~5 s each. Run 4 adds
  `refs::a_ref_of_a_closed_tab_is_stale_in_another_tab`. After run 4,
  `api::the_same_call_id_answers_from_the_journal_without_acting_again` was changed to read
  `call_conflict` typed, so its text must carry the code and next step. It passed together
  with the closed-tab and timeout cases in a targeted run (3/3).
- Only sometimes passing: none seen (n=4 per case; n=1 for the closed-tab case).
- `reset` never had to cancel a leftover call (no "reset: cancelled" line in any run).

Split of the failures:

- Daemon bugs: none found.
- Wrong harness or fixture, all fixed:
  1. `Session::reset` opened before it closed. It now cancels leftover calls, then closes
     down to one tab (answering dialogs first), then opens. It works with a full budget, open
     dialogs and pending loads. Pinned by
     `popups::the_next_case_starts_clean_whatever_this_one_leaves`, which leaves eight tabs,
     an alert behind, an armed `beforeunload`, `busy.html` and a tab waiting 60 s for an
     answer, then opens the next session.
  2. `popups::a_ninth_tab_is_refused` left eight tabs. It now closes the seven it opened
     (`Session::close_tab`) and checks that one is left.
  3. `selects::hover_opens_a_menu_whose_links_then_appear`: the page was wrong, not the test.
     The race is the driver side's trace: the link's click closes the menu, then the
     `mouseleave` that follows overwrote `카테고리: 가전` with "메뉴가 닫혔습니다". The page
     contradicted its own spec, and a person's mouse got the same, so `mouseleave` now
     changes nothing once the menu is closed. The case also checks with `lacks`, a second
     later, that the status was not overwritten. Against the old page the case fails ("the
     page does not show 카테고리: 가전", targeted run).
  4. `users::nobody_reaches_the_tools_but_not_control_or_the_tokens` failed only in the driver
     side's scratch container (tokens by `--env-file`). Under `dev/e2e.sh` it passes.
- Tightened after the driver side's answers (pass in run 4):
  - The timeout case checks the error message for what was waited for, the title and the
    address.
  - New closed-tab `stale_ref` case.
  - After a kill, the restart case checks that refs are `stale_ref` and the counter is
    higher.
- New fixture link `nav-timing.html` "멈춘 페이지 열기 (60초)" (`/slow?ms=60000`), for a tab that
  is still waiting when an act returns. In `fixtures/README.md`.

| Case | Before (coordinator) | Run 1 | Run 2 | Run 3 | Run 4 |
|---|---|---|---|---|---|
| `api::a_call_running_when_chromium_dies_ends_with_browser_restarted` | pass | pass | pass | pass | pass |
| `api::a_download_is_an_event_not_a_navigation` | pass | pass | pass | pass | pass |
| `api::arguments_outside_the_schema_are_refused_with_400` | pass | pass | pass | pass | pass |
| `api::cancel_stops_a_call_while_it_waits` | pass | pass | pass | pass | pass |
| `api::closing_the_connection_cancels_the_call` | pass | pass | pass | pass | pass |
| `api::private_link_local_and_unspecified_addresses_are_blocked_whatever_the_settings` | pass | pass | pass | pass | pass |
| `api::the_agent_token_reaches_the_tools_only` | pass | pass | pass | pass | pass |
| `api::the_same_call_id_answers_from_the_journal_without_acting_again` | pass | pass | pass | pass | pass |
| `api::the_same_call_id_while_the_first_call_runs_waits_for_its_result` | pass | pass | pass | pass | pass |
| `api::urls_other_than_http_and_https_are_blocked` | pass | pass | pass | pass | pass |
| `covered::a_cookie_card_obscures_the_button_under_it` | pass | pass | pass | pass | pass |
| `covered::a_modal_backdrop_obscures_the_page_and_is_named_by_its_dialog` | pass | pass | pass | pass | pass |
| `dialogs::alert_confirm_and_prompt_are_answered_by_dialog_steps` | pass | pass | pass | pass | pass |
| `dialogs::an_alert_that_blocks_load_ends_the_wait` | pass | pass | pass | pass | pass |
| `dialogs::an_open_dialog_stops_the_batch_until_it_is_answered` | pass | pass | pass | pass | pass |
| `dialogs::closing_a_tab_does_not_ask_beforeunload` | pass | pass | pass | pass | pass |
| `dialogs::leaving_unsaved_text_asks_beforeunload` | pass | pass | pass | pass | pass |
| `forms::a_get_form_sends_its_fields_in_the_query` | pass | pass | pass | pass | pass |
| `forms::a_post_form_is_filled_checked_selected_and_sent` | pass | pass | pass | pass | pass |
| `forms::extract_form_lists_the_fields_and_their_values` | pass | pass | pass | pass | pass |
| `forms::hangul_reaches_a_field_that_checks_composition` | pass | pass | pass | pass | pass |
| `frames::a_cross_site_frame_in_its_own_process_is_reachable` | pass | pass | pass | pass | pass |
| `frames::a_same_origin_frame_is_filled_clicked_and_navigated` | pass | pass | pass | pass | pass |
| `frames::nested_frames_on_both_sides_of_an_origin_boundary` | pass | pass | pass | pass | pass |
| `index::extract_links_gives_each_link_its_name_and_address` | pass | pass | pass | pass | pass |
| `long_page::a_full_snapshot_is_cut_and_continued_by_its_id` | pass | pass | pass | pass | pass |
| `long_page::extract_reads_text_links_and_a_table_in_pages` | pass | pass | pass | pass | pass |
| `long_page::find_reaches_the_bottom_and_a_click_scrolls_there` | pass | pass | pass | pass | pass |
| `long_page::the_viewport_snapshot_counts_what_is_below` | pass | pass | pass | pass | pass |
| `mcp::cancelling_an_mcp_call_or_closing_stdin_stops_it_in_the_daemon` | pass | pass | pass | pass | pass |
| `mcp::mcp_as_nobody_serves_the_tools_and_passes_refusals_on_as_tool_errors` | pass | pass | pass | pass | pass |
| `navigation::a_connection_closed_without_an_answer_is_navigation_failed` | pass | pass | pass | pass | pass |
| `navigation::a_form_sent_through_a_redirect_lands_on_its_target` | pass | pass | pass | pass | pass |
| `navigation::a_long_poll_does_not_hold_the_page` | pass | pass | pass | pass | pass |
| `navigation::a_page_that_never_goes_quiet_settles_at_the_cap_without_failing` | pass | pass | pass | pass | pass |
| `navigation::a_response_slower_than_the_step_limit_is_a_timeout` | pass | pass | pass | pass | pass |
| `navigation::a_slow_response_after_a_click_is_waited_for` | pass | pass | pass | pass | pass |
| `navigation::back_and_forward_move_through_the_tab_history` | pass | pass | pass | pass | pass |
| `navigation::navigations_that_start_late_are_caught_by_until` | pass | pass | pass | pass | pass |
| `navigation::single_page_navigation_stays_in_the_document_and_keeps_refs` | pass | pass | pass | pass | pass |
| `navigation::the_observation_waits_for_a_fetch_to_render` | pass | pass | pass | pass | pass |
| `popups::a_ninth_tab_is_refused` | pass | pass | pass | pass | pass |
| `popups::a_window_open_popup_is_a_tab_that_can_write_back_and_close` | fail | pass | pass | pass | pass |
| `popups::target_blank_links_open_tabs_with_and_without_an_opener` | fail | pass | pass | pass | pass |
| `popups::the_next_case_starts_clean_whatever_this_one_leaves` | n/a | pass | pass | pass | pass |
| `refs::a_button_turned_link_is_rebound_as_a_compatible_role` | fail | pass | pass | pass | pass |
| `refs::a_redrawn_list_rebinds_one_candidate_and_refuses_two` | fail | pass | pass | pass | pass |
| `refs::a_ref_of_a_closed_tab_is_stale_in_another_tab` | n/a | n/a | n/a | n/a | pass |
| `refs::a_ref_of_another_tab_is_unknown_there` | fail | pass | pass | pass | pass |
| `refs::a_removed_element_has_no_candidate` | fail | pass | pass | pass | pass |
| `refs::a_search_box_swapped_for_a_combobox_is_rebound` | fail | pass | pass | pass | pass |
| `refs::refs_go_stale_when_their_document_goes` | fail | pass | pass | pass | pass |
| `refs::refs_the_daemon_never_gave_are_unknown` | fail | pass | pass | pass | pass |
| `restart::a_call_cut_off_by_a_kill_is_not_done_again_after_the_restart` | fail | pass | pass | pass | pass |
| `restart::cookies_survive_a_clean_restart` | fail | pass | pass | pass | pass |
| `secrets::secret_fields_refuse_text_but_take_enter` | fail | pass | pass | pass | pass |
| `secrets::secret_values_never_appear_in_results` | fail | pass | pass | pass | pass |
| `selects::a_native_select_takes_select_and_a_built_listbox_takes_clicks` | fail | pass | pass | pass | pass |
| `selects::a_scroll_container_hides_its_clipped_items_and_scrolls_inside` | fail | pass | pass | pass | pass |
| `selects::hover_opens_a_menu_whose_links_then_appear` | fail | pass | pass | pass | pass |
| `selects::scrolling_to_the_bottom_loads_the_feed_once_each_time` | fail | pass | pass | pass | pass |
| `shadow::open_and_closed_shadow_roots_are_reachable` | fail | pass | pass | pass | pass |
| `shadow::slotted_content_follows_its_slot` | fail | pass | pass | pass | pass |
| `states::a_contenteditable_editor_takes_fill` | fail | pass | pass | pass | pass |
| `states::a_hidden_block_appears_once_expanded` | fail | pass | pass | pass | pass |
| `states::controls_that_cannot_be_seen_are_not_visible` | fail | pass | pass | pass | pass |
| `states::disabled_and_aria_disabled_controls_are_disabled` | fail | pass | pass | pass | pass |
| `states::read_only_and_disabled_inputs_refuse_text` | fail | pass | pass | pass | pass |
| `unnamed::duplicate_names_are_told_apart_by_their_heading` | fail | pass | pass | pass | pass |
| `unnamed::unnamed_controls_carry_hints_and_still_work` | fail | pass | pass | pass | pass |
| `users::nobody_reaches_the_tools_but_not_control_or_the_tokens` | fail | pass | pass | pass | pass |
| `waits::a_batch_stops_at_its_limit` | fail | pass | pass | pass | pass |
| `waits::a_wait_that_does_not_hold_is_a_timeout_that_says_what_the_page_shows` | fail | pass | pass | pass | pass |
| `waits::until_gone_and_wait_gone_hold_once_the_element_goes` | fail | pass | pass | pass | pass |
| `waits::wait_ms_waits_that_long` | fail | pass | pass | pass | pass |


## R1 fold-in results (part 1), 2026-12-04

From `scratchpad/m1base` (the m1 checkpoint with my paths synced over it), image
`localhost/nodeul-browser:harness` (same ID as `:dev`, 581ff7913a44: the checkpoint's
daemon), container `nodeul-browser-e2e-h` on 127.0.0.1:17318, two full runs, then
`dev/smoke.sh --no-build` as `nodeul-browser-smoke-h` on 17319: all checks passed, including
the new env-token section (Xvnc, openbox, chromium, chrome_crashpad read, none with a
`NODEUL_BROWSER_` variable; the daemon has both token variables).

Each run: 96 of 98 passed (329 s), restart 3 of 3 (10 s). The two failures are the same in
both runs and are a product finding (A8, "For the driver side" below), not flakiness. No case
passed only sometimes. "new" marks cases that the coordinator's gate run (73 + 2) did not have.

| Case | New | Run 1 | Run 2 |
|---|---|---|---|
| `api::a_call_running_when_chromium_dies_ends_with_browser_restarted` |  | pass | pass |
| `api::a_download_is_an_event_not_a_navigation` |  | pass | pass |
| `api::arguments_outside_the_schema_are_refused_with_400` |  | pass | pass |
| `api::cancel_stops_a_call_while_it_waits` |  | pass | pass |
| `api::closing_the_connection_cancels_the_call` |  | pass | pass |
| `api::private_link_local_and_unspecified_addresses_are_blocked_whatever_the_settings` |  | pass | pass |
| `api::the_agent_token_reaches_the_tools_only` |  | pass | pass |
| `api::the_same_call_id_answers_from_the_journal_without_acting_again` |  | pass | pass |
| `api::the_same_call_id_while_the_first_call_runs_waits_for_its_result` |  | pass | pass |
| `api::urls_other_than_http_and_https_are_blocked` |  | pass | pass |
| `blocked::a_frame_on_a_refused_address_is_not_shown` | new | pass | pass |
| `blocked::a_link_or_a_script_to_a_refused_address_leaves_the_tab_blank` | new | pass | pass |
| `blocked::a_name_that_resolves_to_a_refused_address_is_judged_by_its_answer` | new | pass | pass |
| `blocked::a_page_that_goes_to_a_refused_address_by_itself_is_stopped` | new | pass | pass |
| `blocked::a_redirect_to_a_refused_address_leaves_the_tab_blank` | new | pass | pass |
| `covered::a_cookie_card_obscures_the_button_under_it` |  | pass | pass |
| `covered::a_modal_backdrop_obscures_the_page_and_is_named_by_its_dialog` |  | pass | pass |
| `dialogs::a_dialog_opened_on_keydown_leaves_no_key_pressed` | new | FAIL | FAIL |
| `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed` | new | FAIL | FAIL |
| `dialogs::alert_confirm_and_prompt_are_answered_by_dialog_steps` |  | pass | pass |
| `dialogs::an_alert_that_blocks_load_ends_the_wait` |  | pass | pass |
| `dialogs::an_open_dialog_stops_the_batch_until_it_is_answered` |  | pass | pass |
| `dialogs::closing_a_tab_does_not_ask_beforeunload` |  | pass | pass |
| `dialogs::leaving_unsaved_text_asks_beforeunload` |  | pass | pass |
| `forms::a_get_form_sends_its_fields_in_the_query` |  | pass | pass |
| `forms::a_post_form_is_filled_checked_selected_and_sent` |  | pass | pass |
| `forms::extract_form_lists_the_fields_and_their_values` |  | pass | pass |
| `forms::hangul_reaches_a_field_that_checks_composition` |  | pass | pass |
| `frames::a_cross_site_frame_in_its_own_process_is_reachable` |  | pass | pass |
| `frames::a_same_origin_frame_is_filled_clicked_and_navigated` |  | pass | pass |
| `frames::a_slow_ad_frame_holds_neither_a_snapshot_nor_the_steps_on_the_page` | new | pass | pass |
| `frames::nested_frames_on_both_sides_of_an_origin_boundary` |  | pass | pass |
| `frames::two_dozen_frames_are_all_read_and_hold_no_step` | new | pass | pass |
| `http::clients_that_send_half_a_head_neither_keep_others_out_nor_stay` | new | pass | pass |
| `http::every_refusal_is_a_json_error_body_on_tcp_and_on_the_agent_socket` | new | pass | pass |
| `index::extract_links_gives_each_link_its_name_and_address` |  | pass | pass |
| `long_page::a_full_snapshot_is_cut_and_continued_by_its_id` |  | pass | pass |
| `long_page::extract_reads_text_links_and_a_table_in_pages` |  | pass | pass |
| `long_page::find_reaches_the_bottom_and_a_click_scrolls_there` |  | pass | pass |
| `long_page::the_viewport_snapshot_counts_what_is_below` |  | pass | pass |
| `mcp::cancelling_an_mcp_call_or_closing_stdin_stops_it_in_the_daemon` |  | pass | pass |
| `mcp::mcp_as_nobody_serves_the_tools_and_passes_refusals_on_as_tool_errors` |  | pass | pass |
| `navigation::a_connection_closed_without_an_answer_is_navigation_failed` |  | pass | pass |
| `navigation::a_form_sent_through_a_redirect_lands_on_its_target` |  | pass | pass |
| `navigation::a_long_poll_does_not_hold_the_page` |  | pass | pass |
| `navigation::a_page_that_never_goes_quiet_settles_at_the_cap_without_failing` |  | pass | pass |
| `navigation::a_response_slower_than_the_step_limit_is_a_timeout` |  | pass | pass |
| `navigation::a_slow_response_after_a_click_is_waited_for` |  | pass | pass |
| `navigation::back_and_forward_move_through_the_tab_history` |  | pass | pass |
| `navigation::navigations_that_start_late_are_caught_by_until` |  | pass | pass |
| `navigation::single_page_navigation_stays_in_the_document_and_keeps_refs` |  | pass | pass |
| `navigation::the_observation_waits_for_a_fetch_to_render` |  | pass | pass |
| `popups::a_ninth_tab_is_refused` |  | pass | pass |
| `popups::a_tab_its_page_closes_leaves_the_steps_after_it_not_run` | new | pass | pass |
| `popups::a_window_open_popup_is_a_tab_that_can_write_back_and_close` |  | pass | pass |
| `popups::target_blank_links_open_tabs_with_and_without_an_opener` |  | pass | pass |
| `popups::the_next_case_starts_clean_whatever_this_one_leaves` |  | pass | pass |
| `reading::a_click_waits_for_what_a_late_shadow_root_draws` | new | pass | pass |
| `reading::a_menu_shown_by_visibility_alone_appears_after_hover` | new | pass | pass |
| `reading::a_page_wider_than_the_window_counts_what_is_beside` | new | pass | pass |
| `reading::page_text_cannot_pass_for_the_tools_lines_or_drive_a_terminal` | new | pass | pass |
| `refs::a_button_turned_link_is_rebound_as_a_compatible_role` |  | pass | pass |
| `refs::a_redrawn_list_rebinds_one_candidate_and_refuses_two` |  | pass | pass |
| `refs::a_ref_of_a_closed_tab_is_stale_in_another_tab` |  | pass | pass |
| `refs::a_ref_of_another_tab_is_unknown_there` |  | pass | pass |
| `refs::a_removed_element_has_no_candidate` |  | pass | pass |
| `refs::a_search_box_swapped_for_a_combobox_is_rebound` |  | pass | pass |
| `refs::refs_go_stale_when_their_document_goes` |  | pass | pass |
| `refs::refs_the_daemon_never_gave_are_unknown` |  | pass | pass |
| `restart::a_call_cut_off_by_a_kill_is_not_done_again_after_the_restart` |  | pass | pass |
| `restart::a_stop_cancels_the_calls_and_closes_half_sent_requests_within_seconds` | new | pass | pass |
| `restart::cookies_survive_a_clean_restart` |  | pass | pass |
| `secrets::a_focus_that_moves_into_a_secret_field_stops_the_typing` | new | pass | pass |
| `secrets::echoed_text_is_cut_and_hidden_where_it_did_not_go_in` | new | pass | pass |
| `secrets::fields_masked_by_style_are_secret` | new | pass | pass |
| `secrets::fields_that_turn_secret_when_focused_refuse_text` | new | pass | pass |
| `secrets::secret_fields_refuse_text_but_take_enter` |  | pass | pass |
| `secrets::secret_values_in_names_cells_and_groups_are_hidden` | new | pass | pass |
| `secrets::secret_values_never_appear_in_results` |  | pass | pass |
| `selects::a_native_select_takes_select_and_a_built_listbox_takes_clicks` |  | pass | pass |
| `selects::a_scroll_container_hides_its_clipped_items_and_scrolls_inside` |  | pass | pass |
| `selects::hover_opens_a_menu_whose_links_then_appear` |  | pass | pass |
| `selects::scrolling_to_the_bottom_loads_the_feed_once_each_time` |  | pass | pass |
| `shadow::open_and_closed_shadow_roots_are_reachable` |  | pass | pass |
| `shadow::slotted_content_follows_its_slot` |  | pass | pass |
| `states::a_contenteditable_editor_takes_fill` |  | pass | pass |
| `states::a_hidden_block_appears_once_expanded` |  | pass | pass |
| `states::controls_that_cannot_be_seen_are_not_visible` |  | pass | pass |
| `states::disabled_and_aria_disabled_controls_are_disabled` |  | pass | pass |
| `states::read_only_and_disabled_inputs_refuse_text` |  | pass | pass |
| `unnamed::duplicate_names_are_told_apart_by_their_heading` |  | pass | pass |
| `unnamed::unnamed_controls_carry_hints_and_still_work` |  | pass | pass |
| `users::nobody_cannot_reach_the_display_or_the_vnc_socket` | new | pass | pass |
| `users::nobody_reaches_the_tools_but_not_control_or_the_tokens` |  | pass | pass |
| `users::the_daemons_children_get_none_of_its_variables` | new | pass | pass |
| `users::the_volume_and_the_run_directory_are_the_daemons_alone` | new | pass | pass |
| `waits::a_batch_stops_at_its_limit` |  | pass | pass |
| `waits::a_wait_as_long_as_a_step_may_take_runs_and_a_longer_one_is_refused` | new | pass | pass |
| `waits::a_wait_that_does_not_hold_is_a_timeout_that_says_what_the_page_shows` |  | pass | pass |
| `waits::until_gone_and_wait_gone_hold_once_the_element_goes` |  | pass | pass |
| `waits::wait_ms_waits_that_long` |  | pass | pass |

Changed besides the new ones: `api::cancel_stops_a_call_while_it_waits` cancels 1 s into the
goto (before, its cancel could land before the first step, which then ran nothing at all) and
checks `[Failed, NotRun]`, "stopped at step 1 of 2 · step 2 not run" and that the step not
run does not echo its text.

## Decisions

- Fixture binary name `nodeul-browser-fixture` (crate `nb-fixture`), like the other two
  binaries. It runs as `nobody` (uid 65534) in the container, so the browser's user still runs
  only the daemon and Chromium (design §3.3).
- Fixture behaviour the README leaves open: a percent escape that is not two hex digits stays
  literal (as browsers do), not a 400; empty pieces between `&` are skipped; a `Cookie` pair
  without `=` lists as `name=`; a dynamic endpoint called with a method it does not list gets
  405 (`HEAD` is allowed wherever `GET` is); unknown extensions are served as
  `application/octet-stream`; a body that fails to arrive makes the server hang up.
- `dev/build.sh` keeps `--locked`; the fixture is opt-in (`--fixture`), so `dev/image.sh` and
  the product image are unchanged.
- CLI exit codes: 0 ok, 1 tool failed (`ok:false`) or `health --ready` not ready, 2 usage
  (clap errors, bad step words, bad call id, unreadable token file, bad `--tcp` address, HTTP
  400), 3 transport or refusal (cannot connect, 401/403/404/409/5xx, unreadable body).
- CLI output: `text` as is, plus a final line break only when it has none. No `--approval`
  flag in M1; an approval token can be passed in JSON input (M2 decides the CLI form).
- `act` input: a single short-form step (`act click e12`), JSON words (each a step object or an
  array of steps; one object with `steps` is the whole argument object), or JSON on stdin
  (`act -`, or no step when stdin is not a terminal). Flags override the same keys of JSON.
- `cancel` without an id sends `{}` (the daemon cancels whatever runs); `health` asks
  `/healthz`, `health --ready` asks `/readyz` (503 is exit 1, not an error).
- MCP: hand-written, newline-delimited JSON-RPC 2.0. Checked the spec on 2026-12-04: the
  current revision 2026-07-28 is stateless (no `initialize`, no `ping`, `server/discover`,
  per-request `_meta` with `io.modelcontextprotocol/protocolVersion` and `clientCapabilities`,
  `resultType`, cache hints), so the server speaks both eras: a request with that `_meta` is
  answered the 2026-07-28 way, anything else the legacy way (`initialize` echoes 2025-11-25,
  2025-06-18 or 2024-11-05 when asked, else offers 2025-11-25; 2025-03-26 is not offered since
  it requires JSON-RPC batches, R1 finding 16). `-32022` lists every version served, legacy
  ones too, as the spec's dual-era example does. Tool names are the
  bare daemon names (`snapshot`, ...), not `browser__snapshot`: an MCP client prefixes the
  server name itself. Unknown tool or non-object arguments: JSON-RPC -32602; a daemon 400 or
  refusal: a tool result with `isError` and the daemon's error text.
- MCP cancellation: `notifications/cancelled` aborts the call's task, which drops its HTTP
  connection; the daemon cancels a call whose connection closes (design §8.2). No response is
  sent for a cancelled request. At stdin EOF the server cancels the calls still running the
  same way, unanswered, and exits 0 at once (coordinator, R1 finding 2). A `tools/call` whose id
  is still running gets -32600. `mcp` refuses `--tcp`: design §8.8 says agent socket only.
- Client time limits (R1 finding 17): a tool call 150 s, `request_help` 11 min, the rest 30 s;
  at the limit the connection closes (so the daemon cancels the call) and the CLI exits 3. If
  the help timeout gets a setting above 10 min, `HELP_LIMIT` in `nb-cli/src/client.rs` must
  follow. Superseded in M2 (`m2-harness.md`): tools 250 s, `request_help` and `events` none,
  `HELP_LIMIT` gone.
- Tokens in the dev containers: podman secrets mounted for uid 1000 only (R1 finding 8). The
  secret store lives in the podman machine, like the volumes; the scripts remove the secrets
  with their container.
- e2e cases assert `data` first and `text` only where pinned: every failure's text contains the
  code and its next-step sentence; a snapshot's text starts with `[browser] tab `; a stale-ref
  failure names the ref. Page outcomes are checked with the daemon's own `wait {text}` (fails
  after the step limit), absences with a full snapshot's text.
- Restart case: `podman stop --time 30` + `podman start` of the e2e container (clean stop),
  then `dev/fixture.sh --restart`; it expects both the persistent and the session cookie,
  as M0 measured (session restore keeps session cookies).
- `aria-modal` pruning (decision 11): `covered::a_modal_backdrop...` prints which way
  Chromium went; `--show-output` puts it in the run's output.
- Timing bounds in the cases are wide but must fail when the behaviour breaks (R1): a long
  poll's `goto` under 8 s (5.5 s expected, 10 s if old requests counted) and its click under
  2 s (3 s cap if busy); a busy page's `goto` 9 to 15 s and click 2.9 to 6 s, each with an
  `unsettled` receipt. They are not performance measurements.
- Secret values (R1 finding 10): the long ones are looked for anywhere in the raw answer; the
  short ones (`482913`, `739`) as standalone numbers in every string of `data` and every text
  line, where only `<n> ms`, `<n> px` and `<n> chars` may hold the same digits.

## For the driver side

- Cargo.lock: the workspace gained `crates/nb-e2e`, and `nb-cli` now has a library target
  and dev-dependencies (`axum`, tokio `process`), while `crates/nb-driver` had no `lib.rs`
  yet, so nothing could update the lock file. The first `cargo` command without
  `--locked` adds them; `dev/build.sh` (which uses `--locked`) fails until then.
- Root `Cargo.toml`: one line added, `nb-cli = { path = "crates/nb-cli" }` in
  `[workspace.dependencies]` (for nb-e2e).

- `cargo fmt --all --check` reports diffs in nb-cdp, nb-daemon and nb-driver (work in
  progress); I format only my files (`rustfmt --edition 2024`), so I do not run `cargo fmt
  --all`.
- Contract questions, answered by the driver side on 2026-12-04 and now pinned:
  - A closed tab's ref used from another tab is `stale_ref`:
    `refs::a_ref_of_a_closed_tab_is_stale_in_another_tab`. Refs from before a restart are
    `stale_ref` and the counter goes on above them: checked after a kill in
    `restart::a_call_cut_off_by_a_kill_is_not_done_again_after_the_restart`.
  - A `timeout` of a `wait` names what was waited for and the page's title and address:
    `waits::a_wait_that_does_not_hold_is_a_timeout_that_says_what_the_page_shows` checks the
    error message (not the observation) for all three.
  - `tab close` reports the remaining tab count: `Session::close_tab`, the ninth-tab case.
- Finding 1: your `config.rs` now refuses `NODEUL_BROWSER_ALLOW_PRIVATE=1` (the e2e container
  exited 2 on it), so the harness switched to `NODEUL_BROWSER_ALLOW_LOOPBACK=1` and
  `dev/run.sh --allow-loopback` before your notes listed the new name. Please list it under
  "For the harness side" (your settings line still names ALLOW_PRIVATE).
  `api::private_link_local_and_unspecified_addresses_are_blocked_whatever_the_settings` pins
  that private, link-local, CGNAT, ULA, unspecified and numeric forms are refused.
- Token plumbing checked on the image of 2026-12-04 04:1x KST (snapshot only):
  `dev/e2e.sh --no-build the_agent_token_reaches_the_tools_only` passed with the daemon reading
  its tokens from the secret files; by hand in a throwaway `nodeul-browser-e2e`: as 65534,
  `snapshot` works, `info`, `cancel` and `--socket control.sock snapshot` exit 3 (Permission
  denied), the environment holds only the `_FILE` names, both files are unreadable.

No daemon bug from the M1 e2e runs (four full runs, every case passing; see "e2e results").

From the R1 fold-in (part 1, 2026-12-04, on the m1 checkpoint; owner now D):

- Decision A8 is not met in Chromium. The release the driver fires while a dialog is open
  is dropped by Chromium: after a `confirm()` opened on `mousedown` and accepted, the page
  shows `마우스: 누름 1, 뗌 0, 클릭 0`; after one opened on `keydown` of Enter and
  dismissed, `Enter: 눌림` (no keyup ever). Drag handlers and key-state trackers stay armed,
  the case the R1 finding names. Cases:
  `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed`,
  `dialogs::a_dialog_opened_on_keydown_leaves_no_key_pressed` (fixture
  `r1/dialog-mousedown.html`). What holds: a later hover reports no button held, and the
  next click works. A fix probably sends the release again once the dialog step has
  answered; the mouse case also checks that no click follows (`클릭 0`).
- The structured `data` carries page strings as the page has them: on
  `r1/hostile-text.html` the snapshot's `observation.page.title` holds a raw U+202E (the
  `text` writes it `\u{202e}`). `--json` prints that. If `data` is meant to be exact (for
  programs, not the model), please say so in your notes and design §4.1; the e2e case now
  checks `text` and `error` only.
- The outline drops C0 controls (ESC, BEL) instead of writing them as `\u{…}`
  (`tree.rs` `squeezed`), unlike D10's "escaped" and unlike dialog messages, which keep
  `\u{1b}`. Harmless; the e2e case pins the escape where it is written (dialog message,
  direction controls in the outline).
- M1's `request_help` 404 says "Do not call it again", while the text form appends
  `invalid_argument`'s next step (fix the arguments and call again). Goes away with M2.
