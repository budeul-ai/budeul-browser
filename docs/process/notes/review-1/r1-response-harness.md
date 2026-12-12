# R1 response: harness side

Answers to `docs/process/notes/review-1/r1-findings-harness.md`, 2026-12-04, by the harness implementer. One
line per finding: **fixed** (how, and what now pins it) or **not fixed** (why). Test names are
`crate::module::case`; `e2e::` cases run under `dev/e2e.sh`. They could not run when this was
first written; on the driver's M1 tree they all pass (see `m1-harness.md`, "e2e results").

## Findings

1. **Fixed (harness part).**
   - The driver's `config.rs` already refuses `BUDEUL_BROWSER_ALLOW_PRIVATE=1`: the e2e container exited 2 on it. So I switched without waiting for `m1-driver.md`, which still names the old setting. `dev/run.sh --allow-loopback`, `dev/e2e.sh`, `dev/fixture.sh` and AGENTS.md now use `BUDEUL_BROWSER_ALLOW_LOOPBACK=1`.
   - The decision that private ranges are never opened is pinned by `e2e::api::private_link_local_and_unspecified_addresses_are_blocked_whatever_the_settings`, for both `goto` and `tab new`. Addresses covered:
     - 192.168.127.254 as a dotted quad, as one number, in hex and in octal;
     - 10/8, 172.16/12, 169.254.169.254, 100.64/10;
     - 0.0.0.0, `[::]`, `[fc00::1]`, `[fe80::1]`, `[::ffff:192.168.127.254]`.
   - The QA parts go to the QA owner.
2. **Fixed.** `nb-cli/src/mcp/mod.rs` aborts every running call at stdin EOF, waits only for the aborts, and returns. Dropping a call drops its connection, which cancels it in the daemon. Module doc and AGENTS.md now say so. Pinned by `nb-cli::mcp::tests::closing_stdin_cancels_the_calls_in_flight_and_stops_at_once`: a fake daemon that never answers, a 5 s limit on the server's exit, the fake sees the drop, nothing answered. Also pinned end to end by `e2e::mcp::cancelling_an_mcp_call_or_closing_stdin_stops_it_in_the_daemon`: the exit is under 3 s, and the call's later click never happens.
3. **QA owner.**
4. **Fixed.** Now `goto < 8_000` and click `< 2_000`, and neither step may carry an `unsettled` receipt. Pinned by `e2e::navigation::a_long_poll_does_not_hold_the_page`.
5. **QA owner.**
6. **QA owner.**
7. **Fixed** for my paths.
   - Changes: AGENTS.md has a rule that anything standing in for the agent runs as `--user 65534:65534`, and the `.mcp.json` example runs as nobody. The `dev/run.sh` header shows tools as nobody and `info` as the daemon's user. `dev/common.sh` probes and reads the fixture as nobody (`agent_user`).
   - Pinned by `e2e::users::nobody_reaches_the_tools_but_not_control_or_the_tokens`. As 65534, `snapshot` works, while `info`, `cancel` and `--socket …/control.sock snapshot` exit 3 with "Permission denied". `info` as the daemon's user works.
   - Also pinned by both `e2e::mcp` cases, which start the server with `podman exec -i --user 65534:65534`.
   - `qa/lib/qa.py:316` is the QA owner's.
8. **Fixed.**
   - The daemon already reads `BUDEUL_BROWSER_{AGENT,CONTROL}_TOKEN_FILE` (`nb-daemon/src/config.rs`).
   - `token_secrets` in `dev/common.sh` creates the podman secrets `<container>-{agent,control}-token` through a pipe, never argv. They are mounted at `/run/secrets/*-token` with uid 1000, gid 1000, mode 0400, and set the `_FILE` variables. `dev/run.sh`, `dev/e2e.sh` and `dev/smoke.sh` use it in place of `--env-file`, and remove the secrets with their container.
   - Checked with a throwaway container: uid 1000 can read the file, 65534 cannot, and only the `_FILE` name is in the exec environment.
   - Pinned by `e2e::users::…`: no `BUDEUL_BROWSER_*_TOKEN` variable, both `_FILE` variables set, both files unreadable to 65534. Only names and "readable"/"unreadable" are printed.
   - `dev/smoke.sh` runs on the secrets and passes. `dev/e2e.sh --no-build the_agent_token_reaches_the_tools_only` passed with the daemon reading its tokens from the secret files.
   - Also checked by hand in a throwaway `budeul-browser-e2e`: as 65534, `snapshot` works, `info`, `cancel` and `--socket control.sock` exit 3 with "Permission denied", the environment holds only the two `_FILE` names, and both files are unreadable. The whole e2e case waits for `act` (`tab new`).
9. **QA owner.**
10. **Fixed.**
    - `secrets.rs` now checks every answer whole: the act observation, the snapshot, `extract form`, and the four `find`s. The long secrets may appear nowhere in the raw JSON. The short ones (`482913`, `739`) may not appear as a standalone number in any string of `data` or in any text line, except as `<n> ms`, `<n> px` or `<n> chars`. So a ref like `e739` or an elapsed `739 ms` cannot cause a false failure.
    - There is no `data.fields[].value` to check: `ExtractData` has only offsets, and the form content is in `text`, which is checked.
    - Added a positive check that both short-secret fields show `secret value=<hidden>`, so the test cannot pass on a page that was never filled.
    - Pinned by `e2e::secrets::secret_values_never_appear_in_results`.
11. **QA owner.**
12. **QA owner.**
13. **Fixed.** `ClientError::Request` maps to exit 2, since it can only come from the token or the address. Its message now says "from the token or address given". Pinned by `nb-cli` `cli::a_token_that_cannot_be_a_header_exits_2_without_calling`: a control character in `BUDEUL_BROWSER_TOKEN` and a two-line token file both exit 2, nothing reaches the fake, and no token is printed.
14. **Fixed.** The busy case asserts the following:
    - The `goto` and the click each carry `Receipt::Unsettled`, and the act text shows it ("still busy").
    - The `goto` takes 9 to 15 s (the step limit), not only under 15 s.
    - The quiet click after 멈추기 has no `Unsettled`.

    Pinned by `e2e::navigation::a_page_that_never_goes_quiet_settles_at_the_cap_without_failing`.
15. **Fixed.** After each count is seen, a `wait {ms: 1000}`, then the same count must still show. Pinned by `e2e::selects::scrolling_to_the_bottom_loads_the_feed_once_each_time`.
16. **Fixed**, in three parts.
    - (a) Dropped 2025-03-26 instead of adding batches: a client asking for it is offered 2025-11-25, and a batch line gets -32600. Both are pinned in `nb-cli::mcp::tests::initialize_offers_the_newest_legacy_version_it_has`.
    - (b) `-32022` `data.supported` now lists all served versions, legacy ones too. The 2026-07-28 versioning page's own example for a dual-era server lists `["2026-07-28", "2025-11-25"]`, and its text says "listing the versions it does support". Pinned by `modern_requests_with_a_bad_meta_are_refused`. `server/discover` still lists only 2026-07-28: its result names the versions for later `_meta` requests, and the spec gives no dual-era example there.
    - (c) A `tools/call` whose id is still running is refused with -32600, and the first call stays cancellable. Pinned by `a_tools_call_with_the_id_of_a_running_call_is_refused`.
17. **Fixed.** `nb-cli/src/client.rs` limits every request with `tokio::time::timeout`:
    - a tool call: 150 s (an `act` batch takes at most 120 s);
    - `request_help`: 11 min (default 10 min, design §13.1 line 918);
    - health, info and cancel: 30 s.

    At the limit the connection closes, which cancels the call. `ClientError::TimedOut` exits 3, and AGENTS.md documents the limits. Pinned by `nb-cli::client::tests::a_daemon_that_never_answers_runs_into_the_limit` (the socket also sees the hang-up) and `calls_may_take_longer_than_the_daemons_own_limits`. The e2e session dropped its own duplicate 150 s timeout.
18. **Fixed.** Removed the 404 → `/v1/info` branch from `nb-e2e/src/env.rs` and `dev/e2e.sh`, and the control-token header file it needed. A 404 is now an error.
19. **Fixed, differently.** The reviewer proposed keeping a set of the tab ids seen since the last reset. I did not do that: a set misses tabs no answer named, and after a container restart it misses restored tabs.
    - Instead, `reset` closes tab numbers below the new tab, downwards, until the close's observation header says one tab is open. That is one call per leftover tab, usually one.
    - `note_tabs`, `HIGHEST_TAB` and their unit test are gone.
    - Every case's `reset` asserts `tabs == 1`, which pins it.
20. **Fixed.**
    - `dev/image.sh` records the tag's image id before the build. After a successful build, it removes that id only when the id has no tag left and no container (`--filter ancestor=`). Otherwise it says why it kept it. Never a prune.
    - Seen working: on this machine the build said "kept the image localhost/budeul-browser:dev named before (971652f95a81): a container uses it", which is the driver's `budeul-browser-dev`.
21. **Fixed.** The message now reads "leave out --tcp (or unset BUDEUL_BROWSER_TCP)". Pinned by `nb-cli` `cli::mcp_refuses_tcp`, which now also runs with only the variable set.
22. **Fixed.** `dev/fixture.sh` needs only podman at the top, and cargo only in the build branch.
23. **Fixed.** The `dev/run.sh` example pipes the header into `curl -H @-`, so the token is in no file and no argv. AGENTS.md states the rule (header file or stdin, never a command line).
24. **Fixed.** `Session::lacks` first runs `wait {ms: 1000}`, and its doc says that text arriving later than that passes. The two current uses still hold: 더보기 is synchronous.

Also from QA (coordinator): **fixed.**
- `image/chromium-policy.json` sets `"NewTabPageLocation": "about:blank"`, and the Containerfile comment says why.
- `dev/smoke.sh` checks that chrome://policy shows `NewTabPageLocation about:blank`.
- It checks that no page target is `new-tab-page`, `newtab` or google:
  - on the first start (empty profile);
  - after every restart (the clean stop, the kill, and the Chromium crash), through `restored_tabs`.
- Coordinator follow-up (the restored `chrome://newtab/` tab answered 502 and `null` passed):
  **fixed**.
  - Cause, reproduced with a throwaway container: right after a restart the restored
    `chrome://newtab/` tab is still navigating (its history entry is `about:blank`,
    transition `reload`), and Chromium answers `Runtime.evaluate` with "Inspected target
    navigated or closed" (-32000), which `/v1/dev/cdp` passes on as 502. 3 s later the same
    call answers `about:blank`. It is Chromium's answer, not the daemon's doing; nothing for
    the driver side.
  - `dev/smoke.sh` now reads each tab's document address from `location.href`, retried for up
    to 5 s, and else from `Page.getNavigationHistory` (the current entry's url, written
    `history: URL`). A new check fails when there is no page target or any tab's address
    cannot be read; the Google check then runs on the targets' urls and those addresses. Tried
    against a throwaway container: right after a clean restart both tabs read; with evaluate
    broken on purpose the history addresses are used; an unknown target reads as nothing and
    counts as unread.

## Contract behaviours with no test

1. **Partly.** Private, link-local, CGNAT, ULA, unspecified and numeric forms are covered by the finding 1 case. Loopback with the setting off cannot run in the e2e container, which needs loopback for the fixture. That is left to the driver's unit tests of the URL rule.
2. **Added.**
   - `e2e::api::closing_the_connection_cancels_the_call`: TCP. The call is dropped after 1 s of a 3 s wait, the click never comes, and the same steps left to run do click.
   - The MCP case for `notifications/cancelled` through `agent.sock`.
3. **Added.**
   - `e2e::api::a_call_running_when_chromium_dies_ends_with_browser_restarted` kills Chromium as the daemon's user during a 5 s wait.
   - `restart::a_call_cut_off_by_a_kill_is_not_done_again_after_the_restart` kills the container (`podman kill -s KILL`) during a call, starts it again, and sends the same `call_id`, expecting `browser_restarted`.
4. **Not added.** `human_in_control`, `paused` and the "after human control" line need the control endpoints (`/v1/control/*`), which are not in the driver's M1 stages so far.
5. **Not added.** With the default 10 min help timeout, a `request_help` case would take 10 min. It waits for the help-timeout setting that QA asked M2 to name.
6. **Not added.** `approval_required`, `page_changed` and decision 8 are M2.
7. **Added.** `e2e::waits::a_batch_stops_at_its_limit` runs four 9 s waits against the default 30 s batch limit. It expects `timeout` after 29 to 36 s, with steps Ok, Ok, Ok, Failed.
8. **Added.** `e2e::waits::wait_ms_waits_that_long` and `until_gone_and_wait_gone_hold_once_the_element_goes` (replace.html, the 공지 landmark).
9. **Added.** `e2e::waits::a_wait_that_does_not_hold_is_a_timeout_that_says_what_the_page_shows`:
   - `wait {gone}` on a button that stays times out at the step limit, and the text names the button's ref or name;
   - `wait {text}` for absent text times out, and the text names the page's title or path.

   The design did not fix the format, so the case accepted either. Since the driver side's
   answer ("a `timeout` names the page's title and address") the case checks the error
   message itself, not the text (whose observation shows the page anyway): what was waited
   for, the title and the address, in both timeouts.
10. **Added.** Through finding 14.
11. **Added.** `e2e::selects::a_scroll_container_hides_its_clipped_items_and_scrolls_inside` checks the region line: `[hidden: 190 below]` before the inner scroll, `[hidden: 190 above]` after it.
12. **Added.** `e2e::long_page::a_full_snapshot_is_cut_and_continued_by_its_id` joins the outlines of parts 1 and 2. The join must be the start of the same snapshot read as one 60,000-character part: no gap, no overlap.
13. **Added** once the driver side answered (2026-12-04: a closed tab's ref used from another
    tab is `stale_ref`; refs from before a restart are `stale_ref`, the counter goes on above
    them).
    - `e2e::refs::a_ref_of_a_closed_tab_is_stale_in_another_tab`.
    - `restart::a_call_cut_off_by_a_kill_is_not_done_again_after_the_restart` now also checks,
      after the kill and restart, that the same button gets a higher ref and that the ref of
      before is `stale_ref`.
14. **Added.** `e2e::refs::a_ref_of_another_tab_is_unknown_there`. The ref still works in its own tab.
15. **Not added.** No fixture page changes its document during a capture on cue, so the retry cannot be triggered deterministically from outside.
16. **Added.** `e2e::navigation::back_and_forward_move_through_the_tab_history` checks the URL and a new-document navigation receipt.
17. **Added.** `e2e::unnamed::duplicate_names_are_told_apart_by_their_heading`: `find` gives the two "전체 보기" buttons contexts naming 공지사항 and 이벤트, and the interactive outline keeps both headings around them.
18. **Added.** `e2e::index::extract_links_gives_each_link_its_name_and_address`.
19. **Added in part.** `e2e::api::the_same_call_id_while_the_first_call_runs_waits_for_its_result` sends the second call 0.5 s into a 2 s call: same answer, one click. The 24 h lifetime is not testable in a run.
20. **Added.** `e2e::mcp::mcp_as_nobody_serves_the_tools_and_passes_refusals_on_as_tool_errors`: a daemon 400 and a failed step both arrive as `isError` with the daemon's text.
21. **Added.** `e2e::unnamed::unnamed_controls_carry_hints_and_still_work`:
    - 10 `icon-pencil` and 10 `icon-trash` hints, `heart.svg` and `share.svg`, the two clickable div/span, and the tel box hinted "받는 분 연락처";
    - clicking by those refs and filling the unnamed field all work.
22. **Added.** Through finding 15.

## Disagreements

- Finding 19: I did not take the set the reviewer proposed, for the reason above.
- Finding 16(a): I dropped 2025-03-26 rather than implementing batches. It is less code, and 2025-06-18 removed batching again.
- Finding 10: the proposed `data` check does not apply, since there is no field value in `ExtractData`. The check runs on every string in `data` instead.

## Checks run

- `cargo clippy -p nb-fixture -p nb-e2e -p nb-cli --all-targets --all-features -- -D warnings`: clean.
- Unit tests: `cargo test -p nb-cli` 34 passed, nb-fixture 22, nb-e2e library 1. The 71 + 2 e2e cases compile.
- `rustfmt --edition 2024` on my files. `cargo fmt --all` is not run, because the driver's crates have work-in-progress diffs.
- `taplo fmt` on my manifests; `cargo deny check` ok; `shellcheck dev/*.sh` clean.
- `dev/smoke.sh` on an image of the current tree, with the policy and the secrets: all checks passed, including the new ones.
  - The first start's tab is target `chrome://newtab/` with document `about:blank`, title "chrome://newtab". The daemon's snapshot shows `about:blank` with an empty outline.
  - A restored background tab has no document until it is shown, so the check also refuses a target URL with `new-tab-page` or google.
  - Without the policy the start page's document is `chrome://new-tab-page/` (QA's handshake record), which the check refuses. Not rerun on an image without the policy.
- `dev/e2e.sh` (step 5) ran after the driver side finished M1: four full runs, every case passing (73 + 2 by run 4). Table and failure split in `m1-harness.md`, "e2e results".
- Left behind: nothing of mine.
  - No containers, volumes or secrets. The anonymous volume my by-hand probe created was removed.
  - `localhost/budeul-browser:dev` is rebuilt from the current tree. The image it named before (971652f95a81) was kept, because `budeul-browser-dev` uses it.
