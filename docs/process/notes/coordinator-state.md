# Coordinator state (main session; rewrite as things move)

Updated 2026-12-04, after launching M1.

- M0: done. Checkpoint of the tree: `.dev-notes/checkpoints/m0.tgz`. 58 unit tests passed
  when the coordinator re-ran them. `dev/smoke.sh` was run by the M0 implementer, not re-run
  by the coordinator.
- M1 running as three background subagents of this session (ids valid only in this session):
  - driver side (Fable): a558115dec294365e; notes `docs/process/notes/m1/m1-driver.md`
  - harness side (Opus xhigh): aa2d8a1e475d1aeab; finished 02:49: `nb-fixture` (22 tests),
    CLI + MCP (30 tests), `nb-e2e` (56 cases, all ignored until `dev/e2e.sh` runs them),
    `dev/e2e.sh`, `dev/fixture.sh`. No e2e case has run against real tools yet. Resume it
    with SendMessage when the driver side lands so it runs `dev/e2e.sh` and sorts failures
    into daemon bugs and wrong tests. Notes `docs/process/notes/m1/m1-harness.md`.
  - QA preparation (Opus xhigh): a99484d2d55e7850d; owns `qa/` (task set, runner with
    Claude Code Haiku 5.5 restricted to the browser MCP server, MCP handshake proof,
    agent-browser baseline on the five public tasks, n=3). Notes `docs/process/notes/m3/qa-notes.md`.
  - document writer (Opus xhigh): a1b68b0766638d17d; finished the post-M0 update of both
    documents. Still to hand it at the next doc pass: `/healthz` liveness + `/readyz`
    readiness (design §8.2, §9.3, §10 probes); M0 checklist items it left unticked for lack
    of a record (coordinator re-ran `cargo test --workspace`: 58 pass, nb-api 29, nb-cdp 17,
    nb-daemon 12); M1 results.
- Rules both implementers follow: `docs/process/notes/design/decisions-after-m0.md`.
- After both implementers report: run workspace-wide fmt, clippy, test, deny, `dev/build.sh`
  (both targets), `dev/smoke.sh`, `dev/e2e.sh` myself; fix or send back failures; save
  checkpoint `m1.tgz` (tar with `--exclude=./.dev-tokens.env --exclude=./target --exclude=./.git
  --exclude=./.dev-notes/checkpoints`); then R1 (independent cold review by Opus xhigh, given the code and
  the contract, not conclusions), then M2.
- To tell the owner at the end: open decisions and their defaults (RFB live view instead of
  CDP screencast; no automation-signal hiding, with `navigator.webdriver` true over the
  pipe; agent may not type secrets; owner-only control; Debian Chromium without Widevine;
  profile persistence across `terraform destroy`, capacity); nothing committed anywhere;
  uncommitted edits in `agent-navigator` (docs/agent-browser/*, README line 15) and the
  workspace root (AGENTS.md row, .gitignore); stale `repository` URL in
  `agent-navigator/Cargo.toml`; the probe's kernel image was removed from podman; M2 will
  vendor noVNC (MPL-2.0) fetched with a package manager at a pinned version.
- 03:05: coordinator re-ran `cargo test -p nb-fixture -p nb-cli` in `target/verify`: nb-cli
  30 pass (13 + 3 + 14), nb-fixture 22 pass, as the harness side reported.
- R1 brief is ready in `docs/process/notes/review-1/r1-brief.md`; M2 inputs in `docs/process/notes/m2/m2-notes.md`.
- Waiting on: driver side (a558115dec294365e) and QA preparation (a99484d2d55e7850d).
- 03:35: QA preparation finished (`qa/`, notes `docs/process/notes/m3/qa-notes.md`). Handshake: Claude Code
  2.1.332 used MCP 2026-07-28 (`server/discover`), listed the five tools, no complaints.
  Baseline (agent-browser 0.45.0, Haiku 5.5, n=3, 15/15 pass; medians turns / tool calls /
  result chars / wall s): github 2/1/1,106/7.6; hn 3/2/31,440/9.8; httpbin 14/13/9,848/16.4;
  kowiki 10/9/21,363/17.8; naver 13/12/42,908/29.8. Runner commands for our tool are at the
  end of `docs/process/notes/m3/qa-notes.md`.
- To do from the QA findings: (1) start page is `chrome://new-tab-page/` (Google's page, with
  Gmail and search links in the first snapshot): make it `about:blank` by managed policy
  `NewTabPageLocation` (image/ policy file) and check the first start and a restored start;
  (2) M2 must name env vars for the per-category guard policy and the help timeout, and say
  what `request_help` returns on timeout; then map them in `qa/lib/qa.py` `DAEMON_ENV`;
  (3) tell the owner: Claude Code puts the signed-in account's email into the model's
  context in QA runs (no supported switch removes it); it never appeared in a tool input or
  a result file (checked over all runs).
- 03:26: driver side reported stage (a) done (snapshot on real Chromium, recordings as test
  data); stages (b)-(e) still to come. Meanwhile started R1 for the finished harness code
  (nb-cli, nb-fixture, nb-e2e, dev/, image/, qa/): reviewer a5ce094579ca1c014 (Opus xhigh),
  findings go to `docs/process/notes/review-1/r1-findings-harness.md`. Fixes go to the harness implementer
  (aa2d8a1e475d1aeab, resumable), together with the `about:blank` start-page policy.
  R1 for nb-driver, nb-cdp, nb-daemon, nb-api waits for the driver side.
- 03:50: R1 harness review done: `docs/process/notes/review-1/r1-findings-harness.md` (3 bugs, 14 risks, 3
  waste, 4 cleanup). Fixes dispatched: harness implementer (aa2d8a1e475d1aeab) writes
  `docs/process/notes/review-1/r1-response-harness.md` and then runs `dev/e2e.sh` when the endpoints exist;
  QA owner (a99484d2d55e7850d) writes `docs/process/notes/review-1/r1-response-qa.md` and recomputes the
  baseline table from stored transcripts; driver side told to rename the URL setting to
  `BUDEUL_BROWSER_ALLOW_LOOPBACK` (loopback only, numeric host forms normalised).
- Doc pass still owed: /readyz, ALLOW_LOOPBACK, unprivileged agent user and token files,
  MCP exit on EOF, about:blank policy, §14.4 wording (characters, model responses vs tool
  calls), M1 results.
- 04:00: QA owner fixed its R1 findings (`docs/process/notes/review-1/r1-response-qa.md`, selftest 44/44).
  Baseline recomputed from transcripts (median model responses / tool calls): github 2/1,
  hn 3/2, httpbin 7/13, kowiki 7/9, naver 11/12; other columns unchanged. Fixture runs still
  set `ALLOW_PRIVATE=1` behind `--network none`; switch `FIXTURE_DAEMON_ENV` in
  `qa/lib/qa.py` to `BUDEUL_BROWSER_ALLOW_LOOPBACK` when the daemon has it.
- 04:25: harness implementer fixed its R1 findings (`docs/process/notes/review-1/r1-response-harness.md`):
  ALLOW_LOOPBACK in scripts, MCP exits on EOF, agent stand-ins run as 65534, tokens as podman
  secrets (0400, uid 1000), about:blank new-tab policy (smoke passes), tighter tests, CLI
  time limits. 57 unit tests in its three packages, 73 e2e cases compile, none run yet
  (needs find/extract/cancel routes). It disagreed on 19, 16a, 10 with reasons (accepted).
  Untested contract items left: control endpoints and request_help (M2), closed tab's ref
  code (asked the driver side), retry on a page changing while read.
  Resume it (aa2d8a1e475d1aeab) to run `dev/e2e.sh` when the driver side finishes.
- 05:10: driver side (a558115dec294365e) finished M1: tools snapshot/act/find/extract,
  cancel, journal (act only), restart behaviour; 150 unit tests in its four crates; it
  reported 71 of 73 e2e pass through its own script (failures: a fixture race in
  `selects::hover_opens_a_menu_whose_links_then_appear`, and its own container's token
  set-up); `popups::a_ninth_tab_is_refused` leaves eight tabs open and breaks later cases
  (harness `Session::reset` opens before it closes). Notes `docs/process/notes/m1/m1-driver.md`.
  Checkpoint `.dev-notes/checkpoints/m1-before-review.tgz`.
- Coordinator's own gate run: `/private/tmp/claude-501/s/554881358648/scratchpad/verify/m1.sh`
  -> `m1.log` beside it (fmt, taplo, clippy, test, deny, shellcheck, both builds, e2e, smoke).
- R1 reviewers running (Opus xhigh, read-only): read half a85ac6f048f9ba261 ->
  `docs/process/notes/review-1/r1-findings-read.md`; act half a0743d09b0fd79c85 -> `r1-findings-act.md`;
  daemon + api a0d1357be31cd140b -> `r1-findings-daemon.md`.
- Coordinator decisions to hand the driver side with the R1 findings:
  1. Middle steps of a batch do not wait for the 300 ms quiet window: after the barrier, if
     no navigation was asked for and the page showed no activity since the action (no
     request started, no DOM change reported), go on at once; if it showed activity, wait
     for 100 ms without activity (3 s at most). The last step keeps the designed windows.
     The observer's first report after an action must not be delayed by coalescing.
     Reason: an 8-step form batch costs 8 x 300 ms today.
  2. A tab whose top document commits at a refused address (redirect or page-initiated
     navigation; by the committed URL's host, and by the response's remote IP if the model
     already has it) is sent to about:blank and the call reports `blocked_url`; a frame at
     a refused address is left out of captures with a note.
  3. `Runtime.enable` on every session stays for now; record it with `navigator.webdriver`
     under the owner's open decision on automation signals and measure both in M3 on the
     bot self-test page. If the owner wants fewer signals: the AutomationControlled flag
     and a pull or promise-based observer instead of the binding.
  4. A pending out-of-process frame left out of a capture gets a note on its iframe line.
  5. Journal covers `act` only (accepted; design to be updated). Typed text in journaled
     `act` responses: keep, document `/data/journal` as sensitive like the profile.
- Harness follow-ups: `Session::reset` must close before it opens (tab-limit case), the
  hover fixture race, and the facts the driver side answered (closed tab's ref is
  `stale_ref`; timeout text names title and address; `tab close` reports remaining count).
- 05:20: coordinator's gate run on the M1 tree: fmt, taplo, clippy -D warnings, cargo deny,
  shellcheck, both musl builds: pass. `cargo test --workspace`: 207 pass (nb-api 34, nb-cdp
  21, nb-cli 16+3+15, nb-daemon 33, nb-driver 62, nb-e2e 1, nb-fixture 22). `dev/smoke.sh`:
  pass. `dev/e2e.sh`: 42 pass, then 29 + 2 fail in cascade with `tab_limit` because
  `popups::a_ninth_tab_is_refused` leaves eight tabs and `Session::reset` opens before it
  closes (harness bug, not the daemon). Harness implementer resumed to fix reset, the hover
  fixture race, and to produce the per-case table from at least two full runs.
- 05:45: R1 daemon review done (`docs/process/notes/review-1/r1-findings-daemon.md`: 4 bugs, 9 risks, 2
  cleanups; worst: refused passwords land in the journal, X display open to every user in
  the container, queued act burns its time limit, a finished act can answer "retry").
  Coordinator decisions on them and on its own changes are in `docs/process/notes/review-1/r1-decisions.md`
  (C1-C4, D1-D12); read/act decisions get appended when those reviews arrive. Then resume
  the driver implementer (a558115dec294365e) with: findings files + decisions file, write
  `docs/process/notes/review-1/r1-response-driver.md`.
- 06:20: all three R1 reviews are in: read (16: 4 bugs, 10 risks), act (22: 9 bugs, 8
  risks), daemon (15: 4 bugs, 9 risks). Decisions for all: `docs/process/notes/review-1/r1-decisions.md`
  (C1-C4, D1-D12, R1-R8, A1-A12, and who fixes what).
  Fix round running: driver fixer = the driver implementer resumed (a558115dec294365e,
  Fable) -> `docs/process/notes/review-1/r1-response-driver.md`; daemon fixer af6560dac70d25bbb (Opus xhigh,
  container `budeul-browser-dev2`, 17313) -> `docs/process/notes/review-1/r1-response-daemon.md`; harness
  implementer (aa2d8a1e475d1aeab) is fixing `Session::reset` and running e2e.
- After the fix round: harness side folds `fixtures/r1/` pages and new e2e cases in (secret
  bypass pages, visibility hover menu, tab closed by page, many iframes, slow ad iframe,
  dialog on mousedown); coordinator re-runs the gate script
  (`scratchpad/verify/m1.sh`), then a doc pass (Opus xhigh) brings `docs/design.md` and the
  plan in line with decisions-after-m0.md, r1-decisions.md and the M1 numbers; checkpoint
  `m1.tgz`; then M2 from `docs/process/notes/m2/m2-notes.md` (A5 gives the control and guard seams).
- 06:50: harness implementer: e2e suite passes on the M1 tree before the R1 fixes: 73 + 2
  cases, four full runs, no flaky case, no daemon bug found; my run's 31 failures were the
  reset order (fixed, pinned by a new case). Hover menu page fixed; smoke's 502 was
  Chromium refusing evaluate on a restored tab still navigating (smoke now retries and can
  fail). Per-case table in `docs/process/notes/m1/m1-harness.md` under "e2e results".
- ~06:35 (clock): daemon fixer (af6560dac70d25bbb) done: `docs/process/notes/review-1/r1-response-daemon.md`.
  Fixed and checked on its container: X authority cookie (D2), children's environment
  allow-list (D6), restart when the CDP connection ends (R5), bounded shutdown (D8: 45.2 s
  -> 0.18 s with queued calls; 25.2 s -> 1.2 s with half-open clients), HTTP limits (D7:
  10 s header/body timeouts, 1 MiB body, 64 connections per listener, oldest idle evicted),
  error bodies (D11/D12), run directory checks, umask 077 and 0700/0600 state (D1d).
  Open on the driver fixer's side: D9 (`CancelOnDrop` in `http/tools.rs`), cancel after all
  steps ran (needs a flag on nb-driver's `Cancel`), one failing nb-daemon test from the D5
  wording, clippy at `nb-cdp/src/connection.rs:405`. Handed on to the driver fixer.
- For M4 manifests (from the daemon fixer): mount the emptyDir at `/run`, not at
  `/run/budeul-browser` (a root-owned run directory is refused); prefer an exec probe or
  `/healthz` + `/readyz` over a bare TCP probe; stop budget about 9 s (browser 7 s, display
  1 s, connections 1 s) against the 30 s grace period.
- For the harness side after the fix round: e2e or smoke checks for X access as nobody,
  child environment names, file modes, error bodies, slow clients, stop time; fold in
  `fixtures/r1/`.
- 08:00: driver fixer (a558115dec294365e) done: `docs/process/notes/review-1/r1-response-driver.md`. All of
  C1-C3, A1-A12, R1-R8, D1(a)(b)(c), D3, D4, D5, D10 and the `wait.ms` item fixed; read
  finding 6 did not reproduce (comment and a settle test instead). 8-step fill batch 2,520 ms
  -> 351.5 ms (its numbers, n=20). 12 new pages under `fixtures/r1/`.
  Coordinator's rulings on what it asked: D1(a) wider hiding (every failed or not-run
  fill/type/dialog shows `<hidden>`): accepted. R4 boundary: accepted. C2 caveats and the
  late-shadow limit: accepted, to be listed in design §16. The handoff text it did not trust
  was mine (SendMessage arrives in its tool stream); the three items it left (cancel after
  all steps ran, `Cdp::closed()` not needed, "service is stopping" reason) and the
  `[still loading]` note for a new empty cross-site frame go to M2's control side.
- 08:05-08:11: coordinator's gate on the R1-fixed tree (`scratchpad/verify/m1.sh`): fmt,
  taplo, clippy, deny, shellcheck, both builds pass; `dev/e2e.sh` (rebuilt image) 73 + 2
  pass. `cargo test --workspace` stopped at nb-daemon: 57 pass, 1 fail,
  `http::serve::tests::a_body_that_is_slow_or_too_large_is_refused_with_an_error_body`
  (panics in `answer()` on an empty read: the 413 answer is lost when the server closes a
  connection whose body it did not read, i.e. a reset; timing dependent). Being measured;
  the fix (drain before close, or a test that cannot race) goes to M2's control side.
- 08:10: doc writer (a1b68b0766638d17d, Opus xhigh) resumed for the second doc pass (design
  and plan in line with decisions-after-m0, r1-decisions, the R1 responses, M1 numbers).
- 08:20: M2 split and interfaces are in `docs/process/notes/m2/m2-plan.md`: three builders (live H =
  new crate nb-live, Opus xhigh; guard G = new crate nb-guard, Opus xhigh; control D =
  nb-daemon, nb-driver, nb-cdp, nb-api, Fable) plus the harness implementer (R1 fold-in,
  then CLI and e2e for M2). Setting names are fixed there. Next after M2: gates, checkpoint
  `m2.tgz`, R2 (review + security pass), M3 QA with Haiku, M4.
- 08:13: gate finished: smoke pass, no leftover containers. Full unit run in a second target
  directory: 285 pass (nb-api 41, nb-cdp 25, nb-cli 16+3+15, nb-daemon 58, nb-driver 104,
  nb-e2e 1, nb-fixture 22). The slow-or-large-body test failed 0 of 40 alone and 1 of 15
  runs of the whole nb-daemon suite: flaky, handed to M2's control side.
  Checkpoint `.dev-notes/checkpoints/m1.tgz` (tree after R1, plus the two empty M2 crates).
- 08:15: M2 started. Skeleton crates `crates/nb-live`, `crates/nb-guard` exist. Builders:
  live (Opus xhigh), guard (Opus xhigh), control (Fable), and the harness implementer
  (aa2d8a1e475d1aeab) resumed for the R1 fold-in (part 1), working from the checkpoint copy
  while the tree moves. Handoffs to builders are written here before they are sent:
  - to harness, part 1: fold `fixtures/r1/` into the site, README and e2e; adapt cases to
    the wire changes in m1-driver.md "For the harness side"; add the daemon fixer's checks
    (X access as nobody, child environment, file modes, error bodies, slow clients, stop
    time); run the suite; then write the list of M2 e2e cases and CLI commands it will add
    in `docs/process/notes/m2/m2-harness.md`. Part 2 (CLI + e2e for M2) comes when the builders report.
- 08:20: running now (ids for SendMessage): live builder a3267548787730f22 (Opus xhigh,
  `crates/nb-live`, notes `docs/process/notes/m2/m2-live.md`, container `budeul-browser-live`, 17314);
  guard builder a89d801ce9173a555 (Opus xhigh, `crates/nb-guard`, notes `m2-guard.md`);
  control builder aa6bb579f706ab472 (Fable, nb-daemon/nb-driver/nb-cdp/nb-api, notes
  `m2-control.md`, container `budeul-browser-ctl`, 17315); harness implementer
  aa2d8a1e475d1aeab (part 1, then writes `m2-harness.md`); doc writer a1b68b0766638d17d
  (second doc pass on docs/). QA owner a99484d2d55e7850d is idle until M3 (it must switch
  `FIXTURE_DAEMON_ENV` to `BUDEUL_BROWSER_ALLOW_LOOPBACK` and map the M2 setting names).
- When they report: (1) doc writer: read its list of note/code disagreements, add the gate
  line to the plan. (2) harness part 1: check the table; then, once control/live/guard have
  reported, send it part 2 (CLI + e2e for M2; write the handoff here first). (3) control
  builder last: re-run the gate script (copy `scratchpad/verify/m1.sh` to `m2.sh`, add
  `--no-fail-fast` to the test step and the two new crates need nothing extra), look at the
  viewer page myself in the browser pane (localhost), checkpoint `m2.tgz`, then R2: four
  cold reviewers (control state machine and request_help; RFB relay and tokens as a
  security review; guard bypasses and binding; daemon wiring, trace, events) plus the
  harness review of the new cases. Then M3 (QA owner + Haiku), M4.
- 08:45: doc writer done (second pass; design 1,247 lines, plan 316). Its placeholder gate
  line in the plan is removed (the next gate is M2's). Notes that disagreed with code were
  written as the code does (list in its report; nothing needs a decision). It added the
  env-only policy note to design §7 from m2-plan.md.
  Carry into harness part 2 (CLI/MCP): the client's `CALL_LIMIT` is 150 s
  (`crates/nb-cli/src/client.rs:23`), but a call may wait 120 s for its turn and then run a
  batch of up to 120 s, and `request_help` waits up to `BUDEUL_BROWSER_HELP_TIMEOUT`
  (default 600 s). Decision: ordinary tools get 250 s on the client; `request_help` gets no
  client-side limit (the daemon ends it; keepalive finds a dead peer). MCP uses the same.
  Carry into the next doc pass (after M2): design §13.1 row 8 must ask adapters for more
  than 240 s and for no limit below the help timeout on `request_help`; M2 as built;
  `docs/process/notes/m3/qa-notes.md` and `qa/README.md` still name ALLOW_PRIVATE (QA owner, M3; the daemon now
  refuses to start with that variable).
- 09:35: harness part 1 done (R1 fold-in): 101 cases (96 + 2 failing e2e, 3 restart), two
  full runs identical, run from the checkpoint copy; smoke pass. 26 new cases. Table in
  `m1-harness.md` "R1 fold-in results". Its e2e/smoke ports are now 17318/17319.
  Two new cases fail and show a product bug: decision A8 does not hold on Chromium. The
  release (mouse up, key up) sent while a dialog is open is dropped: after a `confirm()` on
  mousedown the page saw 1 down, 0 up; after one on Enter's keydown no keyup arrives.
  Cases: `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed`,
  `dialogs::a_dialog_opened_on_keydown_leaves_no_key_pressed`.
  Handoff to the control builder (aa6bb579f706ab472), sent 09:36:
  1. Fix A8: send the release again once the dialog step has answered (or whatever makes
     the page see the up event); pages `fixtures/r1/dialog-mousedown.html` and the keydown
     page named in m1-harness.md.
  2. `data` keeps page strings exactly (a raw U+202E in `observation.page.title`): that is
     decided as intended, `data` is data and only `text` and `error` are sanitised; add one
     sentence to the notes so adapters know they must not show `data` strings unescaped.
  3. Low priority: the outline drops ESC and BEL where D10 says `\u{...}`; find out whether
     Chromium or the driver drops them and write the answer; fix only if it is the driver.
  4. Settings must accept short values for tests: help and idle timeouts 1 to 86,400 s,
     approval TTL 1 to 3,600 s.
  5. Read `docs/process/notes/m2/m2-harness.md` "what I need from D" and answer it in m2-control.md.
  Coordinator's answers to the harness's three questions (for part 2):
  - `approve` and `live-token` print the token on stdout as their result (that is what the
    command is for) and take `--out FILE` (0600) to write it to a file instead; every
    script and test in this repo uses `--out`, so no token lands in a log.
  - e2e phases: the main phase runs with the default policy (`ask` everywhere), not
    `allow`: every M1 case the guard stops is a finding to judge (right: the case gets an
    approve-and-retry helper; wrong: a guard bug for G). A second phase has one `deny`, a
    strict origin and the short limits (help 15 s, idle 20 s, approval TTL 10 s).
  Also sent 09:37 to the live builder (a3267548787730f22) and the guard builder
  (a89d801ce9173a555): answer the harness's questions for your side at the top of
  `docs/process/notes/m2/m2-harness.md` ("H (live)": viewer path and subprotocol, close codes, lowest
  and default `ttl_s`, socket mode and clipboard flags; "G (guard)": expected category per
  guarded fixture control, what a token on another call or step gives) in your own notes'
  "For the other sides" section. Live tokens must accept a `ttl_s` as low as 1 s.
- 10:15: live builder (a3267548787730f22) done: `crates/nb-live` (3,856 lines of Rust with
  tests and examples), notes `docs/process/notes/m2/m2-live.md`. My own run: `cargo test -p nb-live`
  29 + 7 pass, clippy clean, `cargo deny check` ok. noVNC 1.7.0 vendored unmodified
  (integrity checked, `vendor/README.md`). Its finding: TigerVNC 1.15 blacklists the Unix
  socket for every viewer after five connections that stall before authenticating; the
  relay now authenticates at Xvnc itself before the upgrade. Daemon binary +842 KB (its
  number, n=1). Not verified by it: the page in a browser outside the container, wss behind
  a proxy, x86_64, the control side's wiring.
  Handoff to the control builder (aa6bb579f706ab472), sent 10:16:
  1. nb-live is ready; wire it from the top section of m2-live.md. Its requirements: merge
     `nb_live::router` outside `authorize`/`limit_body`, on TCP and the control socket only;
     `http/serve.rs` needs `.with_upgrades()` or the WebSocket never connects; set
     `TCP_NODELAY` on accepted TCP sockets; never log `/v1/live` URIs or queries; upgraded
     WebSockets run outside the 64-connection cap and outside graceful shutdown, so shutdown
     must end them inside the stop budget.
  2. The Xvnc argument list is the control builder's from now on. Verify on the image's
     TigerVNC 1.15.0 and add `-AcceptSetDesktopSize=0` and `-UseBlacklist=0` (the socket is
     0600 and only the daemon connects); and close the runtime override of the clipboard
     settings if Xvnc has a way (`-AllowOverride` or the like), since `vncconfig` could
     otherwise turn `SendCutText` back on.
- 10:35: guard builder (a89d801ce9173a555) done: `crates/nb-guard` (7,063 lines with tests),
  notes `docs/process/notes/m2/m2-guard.md`. My own run: `cargo test -p nb-guard` 62 pass, clippy
  clean. On its own table of 230 cases: precision 104/105, recall 104/107 (its numbers).
  Strict list: 34 hosts with sources (KG Inicis, NHN KCP, NICE Payments, six Korean banks,
  Stripe, PayPal, Adyen, Square, Klarna, Amazon Pay); Naver Pay, KakaoPay, Toss Payments,
  PortOne could not be cited and are candidates in the notes only (tell the owner: add with
  `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS`). Two M1 e2e cases will stop under `ask`, rightly:
  `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed` ("주문 취소") and
  `api::a_download_is_an_event_not_a_navigation` (CSV link); harness part 2 handles them.
  Handoff to the control builder (aa6bb579f706ab472), sent 10:36:
  1. nb-guard is ready; wire it from the top section of m2-guard.md (settings through
     `GuardConfig::from_env`; `check`, `preflight`, `approve`).
  2. `BUDEUL_BROWSER_APPROVAL_TTL` is 1 to 3,600 s (the guard enforces that; the control
     notes say 86,400).
  3. Facts the guard asks for beyond the plan, all optional, supply what one round trip can
     give: `Page.document`, `Target.context`, `Target.node`, `Target.frame_origin`,
     `Form.method`, accept or dismiss on dialogs. Without `context` or `node` one approval
     for a "해지" row opens any identical row, so `node` matters.
  4. Enter in a textarea is `Other` (it inserts a line); Enter outside a form passes the
     nearest send button's text as `submit_text`.
  5. Page facts are printed only through the driver's quoting for page text, never at the
     start of a line. The `approval` argument of `act` is never journaled, traced or logged.
  6. Decided: add the guard's reason (rule and matched words) and the target's context to
     `StepFacts` in nb-api, so a person sees why a step stopped.
- Correction (clock 09:19): the entry labels "09:35", "10:15" and "10:35" above were written
  without looking at the clock. They stay as labels because the handoff messages name them;
  the real times were about 09:01 (harness part 1), 09:10 (live builder), 09:19 (guard
  builder). From here on entry times are read from `date`.
- 09:19: only the control builder (aa6bb579f706ab472) is running; it has `control.rs`,
  `http/help.rs`, `http/people.rs`, `trace.rs`, `rules.rs` in nb-daemon and has not started
  its container yet. Three handoffs are queued for it (A8 bug and settings; nb-live wiring
  and Xvnc flags; nb-guard wiring). Waiting: harness part 2, the M2 gate, R2, M3, M4.

## 10:56 — user direction on QA, control builder done, two handoffs

- **User, about 10:50:** "Agent Navigator 웹을 테스트하는게 아니라 네이버쇼핑 네이버 지도 같은
  페이지들을 기준으로 QA해야지". Decision (mine): real Korean service pages become the main
  QA set (`set: "kr"`) and results are reported on them first. The old public tasks (HN,
  GitHub, httpbin, ko.wikipedia) stay as a small comparison set; fixture tasks stay for
  regression and for flows that must not run on real sites (payment approval, sign-in).
  Saved in memory (`budeul-browser-qa-with-haiku.md`).
- **My probe with the M1/R1 image** (container `budeul-browser-naverprobe`, outputs in
  `scratchpad/naver-probe/`):
  - Naver Shopping: `search.shopping.naver.com/search/all?query=…` answers with the page
    "쇼핑 서비스 접속이 일시적으로 제한되었습니다" on the first request, and
    `shopping.naver.com/ns/home` shows a receipt CAPTCHA ("보안 확인을 완료해 주세요"). Cause not
    known (new profile, automation signals, Linux browser, or the address). Two requests
    only; nobody solves or goes around it. The designed way is a person through the live
    view, then the profile keeps the session; not tried yet.
  - Naver Map: opens (6.9 s to settle), Korean search works, the cross-site frame "Naver
    Place Search" is read with refs in the same outline.
  - Findings on Naver Map: (1) `click e101` on the place name button inside that frame fails
    `obscured` "is covered by nothing" (a toggle in the same frame clicks fine); (2) 48 empty
    `- group` lines under the map `application` in every outline (48 of 137 lines); (3)
    `[above] 0 px more: 2 links`; (4) a map marker `generic` with a ref answers
    `not_visible` "has no area to click"; (5) a button's name runs words together
    ("운영 중21:00에 운영 종료") beside a text child that has the space.
  - Building `localhost/budeul-browser:realsite` from the M2 tree to see these again there.
- **Control builder (aa6bb579f706ab472) done**: notes `docs/process/notes/m2/m2-control.md` (482 lines).
  Its gates: fmt, taplo, clippy, deny clean; `cargo test --workspace` 429 pass; both musl
  builds; `dev/e2e.sh` not run. Blocking item it found outside its files: the `Frame`
  mouse binding in `image/openbox.xml` swallows every left click through the live view.
- **Handoff to the harness (aa2d8a1e475d1aeab), part 2, sent 10:56:**
  1. Read `docs/process/notes/m2/m2-control.md` "For the other sides" (routes, bodies, wire changes,
     what each e2e has to do, the three existing cases that fail).
  2. `image/openbox.xml`: delete the `Frame` context (item 1 there) and prove a left click
     through the live view reaches a field that does not focus itself.
  3. CLI: `state`, `control take|release|pause|resume`, `live-token`, `preflight`,
     `approve`, `events`, `trace`, `screenshot`, `act --approval`, `request_help` as a
     tool. `approve` and `live-token` print the token on stdout and take `--out FILE`
     (0600); scripts and tests in the repository always use `--out`. Client limit 250 s for
     ordinary tools, none for `request_help`.
  4. MCP: the `request_help` tool, the `approval` argument of `act`, the new error codes;
     strings from `data` are escaped before they are shown.
  5. e2e: the M2 cases of `m2-harness.md`; main phase with the default policy `ask`, second
     phase with one `deny`, a strict origin and short limits (help 15 s, idle 20 s, approval
     TTL 10 s). Adapt the three existing cases the control notes list. Live cases: click,
     wait 100 ms or for an update, then type.
  6. `dev/build.sh` prints sizes from the wrong directory under `CARGO_TARGET_DIR`.
  7. Do not touch `qa/` (the QA owner is rewriting the task set) or nb-driver, nb-daemon,
     nb-guard, nb-live sources; report what needs changing there.
- **Handoff to the QA owner (a99484d2d55e7850d), sent 10:56:** rebase QA on real Korean
  service pages. Full text below ("QA rebase brief").

### QA rebase brief (10:56)

Goal: the QA task set judges budeul-browser on the pages agents will really use. Main set
`kr`: Naver Map and Naver Shopping first, then Naver search and two or three other Korean
services of the same kind. Old public tasks become set `global` (comparison only).

1. Probe first, with the CLI in a container from `localhost/budeul-browser:realsite` (M2
   daemon, built by the coordinator; if the tag is missing use `:harness`), as uid 65534
   through `agent.sock`. Write what each page gives in `docs/process/notes/m3/real-sites.md`: for every
   product problem a title, the exact commands, the output lines that show it, and what a
   model would need instead. Start from the five findings above and confirm or correct them.
2. Rules on real sites, no exceptions: no sign-in; never solve, retry around or otherwise
   get past a CAPTCHA, block page or bot check, and change nothing in the browser to avoid
   one (no flags, no user agent, no scripts); record it and stop on that site. The address
   is the user's own, so keep the load low: at most 20 page loads per site in an hour on
   shopping sites, one container at a time, no loops. Never press buy, pay, order or send.
3. Tasks (about 12), each with a check that is code, not a model:
   - Naver Map: a place's road address and phone (a fixed fact as the reference where one
     holds); the first three places of a category search near a station; a public-transport
     route between two named places with its time; today's opening hours of a named place.
   - Naver Shopping: search, sort by lowest price, first three names and prices (prices must
     rise and be read from tool output); a catalogue item's lowest price and number of
     sellers; a filter by brand or price; on a product page choose an option and quantity
     and read the total, stopping before the buy button. These are expected to end
     `blocked` today; keep them, count `blocked` on its own, and add a way to run a task on
     a profile a person prepared through the live view (a volume given to the run), marked
     in the record.
   - Naver search: keep the existing task; add one that reads a widget (weather or
     exchange rate).
   - Others: Kakao Map place search; one more shop (11st, Gmarket or Coupang; `blocked` is a
     result); one bookshop search (Yes24 or Kyobo) with price and publisher.
4. Runner: `--set kr`; `blocked` and its reason in the summary per site; map the M2 setting
   names in `DAEMON_ENV`; `FIXTURE_DAEMON_ENV` uses `BUDEUL_BROWSER_ALLOW_LOOPBACK`; fix
   `docs/process/notes/m3/qa-notes.md` and `qa/README.md`. The image tag is an option of the run.
5. Do not run the Haiku batches yet. One trial run per new task with `--label trial` is
   enough to prove the task and its check; the measured runs come after the fix round.
6. Stay inside `qa/` and `docs/process/notes/m3/real-sites.md`. Product bugs are reported, not fixed.

## 10:57 — real-site findings to the control builder, R2 reviewers started

- `localhost/budeul-browser:realsite` (6c21a5065b34) is the M2 tree as the control builder
  left it. On it the Naver Map click still fails the same way.
- **Handoff to the control builder (aa6bb579f706ab472), sent 10:57: driver fixes from real
  pages.** Reproduce in a container from `:realsite` (CLI as uid 65534), fix in nb-driver,
  add a fixture and an e2e-able unit of proof for each, keep the gates clean, notes in a new
  section "Real-site fixes" of `m2-control.md`. Low load on the real site (it is the user's
  address); no sign-in; never get past a block page or CAPTCHA.
  1. `act goto https://map.naver.com/p/search/노들섬` then `click` the place name button
     inside the frame "Naver Place Search" (`button "노들섬"`): `obscured` "is covered by
     nothing". That text is `reaches()` in `page.js` when `elementOf(hit)` or
     `elementOf(this)` is null. Guess, not checked: the hit node is not an element the page
     script can hold (a pseudo-element of a stretched link, or a node of another document).
     A toggle button in the same frame clicks fine. Find the cause; a click on a link whose
     `::before`/`::after` covers the card must reach it.
  2. Every outline of that page has 48 lines `- group` with no name, no ref and no children
     under the map `application` (48 of 137 lines). Empty unnamed nodes without a ref carry
     nothing: drop them, or fold a run into one line with a count.
  3. `[above] 0 px more: 2 links` when nothing is above.
  4. Map markers get a ref (`generic [ref=e78] clickable`), and `click` answers
     `not_visible` "has no area to click". Either they have an area a click can use or they
     should not be offered as clickable.
  5. A name runs words together: `button "운영 중21:00에 운영 종료"` beside its text child
     "운영 중 21:00에 운영 종료". The name should have the space, and the child that repeats
     the name should not be printed.
  More will follow from the QA owner's probe (`docs/process/notes/m3/real-sites.md`).
- **R2 started 10:57:** four cold reviewers (Opus 5.5 xhigh), read-only, findings in
  `docs/process/notes/review-2/r2-findings-{control,live,guard,wiring}.md`. Fix round after the harness's
  part 2 and my gate.
- 10:59: running now, seven agents. Harness part 2 (aa2d8a1e475d1aeab), QA owner on the
  rebase (a99484d2d55e7850d), control builder on the five real-site driver fixes
  (aa6bb579f706ab472), R2 reviewers: control a98eee5962b1d7f5f, live a94af393347b9e499,
  guard a79a83b982dcd7bab, wiring a03c492834c3b7f1a (findings in
  `docs/process/notes/review-2/r2-findings-{control,live,guard,wiring}.md`).
  When they report: (1) harness and control builder both done -> my gate (copy
  `scratchpad/verify/m1.sh` to `m2.sh`, add `--no-fail-fast`), look at the viewer page in
  the browser pane, checkpoint `m2.tgz`. (2) R2 findings -> rule on each, one fix round
  (control builder for nb-daemon and nb-driver; live and guard fixes to an Opus fixer each
  or the same builder, by size). (3) QA owner done -> pass its new driver findings to the
  fix round, then the measured Haiku runs on set `kr` first (n=3), agent-browser on the
  same tasks for comparison. (4) Ask the user to pass Naver Shopping's check once through
  the live view on a kept profile, if they want shopping measured beyond "blocked".
  My probe container is removed; `budeul-browser-liveshow` is somebody's leftover (not the
  control builder's), look before removing.
- 11:14: R2 control reviewer (a98eee5962b1d7f5f) done: 0 critical, 3 major, 7 minor in
  `docs/process/notes/review-2/r2-findings-control.md`; seven proved by tests in a scratch copy (deleted).
  Majors: (1) a batch a person takes over still reports page events from the time the
  person held the browser (`act.rs:308`; proved with an alert text), waits read the page up
  to 10 s after the take; (2) a waiting `request_help` uses up the "a person had the
  browser" signal, so a `snapshot` spanning take and release shows the page as the person
  left it mid-way, and a running `act` carries on untold (`help.rs:79-82`, traced only);
  (3) `type` keeps sending keys after a take (`steps.rs:481-520`). All three go to the fix
  round as must-fix. Minors: refusals queue behind the running call (up to 120 s), refused
  calls are journaled for 24 h, a dropped agent connection withdraws the help request so a
  retry gets `cancelled`, and five smaller ones.
- 11:16: R2 live reviewer (a94af393347b9e499) done: 0 critical, 6 major, 6 minor in
  `docs/process/notes/review-2/r2-findings-live.md` (two majors proved by a test, the rest read only). The
  relay's frame path and the input filter held. My rulings for the fix round:
  1. Fullscreen phishing (a page goes fullscreen and draws a fake address bar while the
     person signs in): must fix. `FullscreenAllowed: false` in `image/chromium-policy.json`,
     and check keyboard lock and pointer lock the same way.
  2. Whoever holds input can read `file:///run/secrets/control-token` in the omnibox
     (Chromium runs as the daemon's uid), install an extension, open DevTools: must fix by
     policy (`URLBlocklist` for `file://*`, `view-source:`, `devtools://*`,
     `chrome://inspect` and the like; `ExtensionInstallBlocklist: ["*"]`;
     `DeveloperToolsAvailability: 2`). A separate uid for Chromium is the structural answer
     and goes to the final report as an open item, not into this round.
  3. Live token in the WebSocket query string: must fix. Carry it in
     `Sec-WebSocket-Protocol` (noVNC `wsProtocols`), the server answers `binary`; the query
     form is removed.
  4. Input is per token, not per connection: must fix. One connection per controller token,
     and only the connection that took control (or the token's single connection) may send.
  5. Expiry and revocation: must fix. A cap per token (controller 1, viewer 2) inside the
     total of 8; connections of an expired token close at expiry unless that token holds
     control (then at release or idle); an expired token no longer works as Bearer on take;
     `DELETE /v1/live-tokens/{id}` revokes and closes.
  6. Minors to fix because they are cheap: empty the X clipboard at hand-back (the daemon
     can send an empty `ClientCutText` on its own RFB connection); a test that checks the
     vendored noVNC files against `novnc.sha256`; cache headers for the viewer's static
     files; cap the compression and quality pseudo-encodings a viewer may ask for if the
     filter can do it in a few lines. Input overlap around take and release: fix together
     with control finding 3. Clear text between proxy and pod: deployment note in M4.
- 11:17: R2 wiring reviewer (a03c492834c3b7f1a) done: 0 critical, 2 major, 6 minor in
  `docs/process/notes/review-2/r2-findings-wiring.md` (read only, no browser started). My rulings:
  1. The release kept after a dialog on mousedown makes the page see a `click` after
     `dialog dismiss` (a real mouse never does): must fix; the release must not produce a
     click in either answer, and the e2e check for no click holds again.
  2. Trace pictures after a person hands back can keep what the person typed for 7 days:
     must fix. No picture of a tab until it has loaded a new document since the hand-back,
     and no picture of a page on a strict origin; the record says the picture was skipped
     and why.
  3. Trace records have no size limit and are outside the cap: must fix (cut addresses and
     names, count records in the cap, sweep the current hour too).
  4. 64 agent calls in flight stop the TCP accept loop, so a person's `take`, the live view
     and `/healthz` get no answer: must fix (the agent scope gets its own lower limit and is
     refused at once with a busy error; control and health always have room).
  5. The awaited "before" picture (45 ms per `act`, 150 ms and no picture on a tab not in
     front): fix. Reuse the previous "after" picture when nothing ran in between, take it
     after the tab is in front, wait only when it is needed.
  6. Minors: the trace queue held up by one slow picture (fix with 5); an expired
     controller token that can still take (same as live ruling 5); `preflight` cannot be
     cancelled (fix if a few lines).

## 11:26 — R2 all four reviews in, real-site driver fixes done, fix round sent

- R2 guard reviewer (a79a83b982dcd7bab) done: 2 critical, 9 major, 11 minor in
  `docs/process/notes/review-2/r2-findings-guard.md` (nine proved by tests against nb-guard; driver and
  daemon parts read only). Criticals: (1) a control named by `value` or `alt` is unguarded
  from the keyboard; (2) an approval covers the button, not the values sent, and preflight
  judges before the fills run. Rulings and owners for the whole round:
  `docs/process/notes/review-2/r2-fix-plan.md`.
- Control builder (aa6bb579f706ab472) done with the five Naver Map fixes (its numbers:
  viewport outline 176 -> 119 lines, tests 460 pass, the place click and a marker click
  work on the real page; fix 1 has no test without Chromium). Fixtures in `fixtures/real/`:
  accepted. `display: contents` elements are still refused: goes to the real-site list.
- Fix round sent 11:26, each told to read `r2-fix-plan.md` first:
  G = guard builder a89d801ce9173a555 (notes `docs/process/notes/review-2/r2-fix-guard.md`),
  L = live builder a3267548787730f22 (notes `docs/process/notes/review-2/r2-fix-live.md`),
  D = control builder aa6bb579f706ab472 (new section "R2 fixes" in `m2-control.md`).
  Harness (aa2d8a1e475d1aeab) told that the tree moves under it and that part 3 follows.
- Still running besides: harness part 2, QA owner (probe and tasks; `real-sites.md` has new
  findings A, C, N, J, H, D, I and more, not assigned yet).
- When the fixers report: harness part 3 (e2e for the changes; list at the end of
  r2-fix-plan.md), then my gate, the viewer in the browser pane, checkpoint `m2.tgz`. When
  the QA owner reports: assign the reading-side findings (outline, extract, find) to the R1
  driver fixer or to D, by who is free; then the measured Haiku runs on set `kr`.

## 11:27 — QA owner done; real-site findings assigned

- QA owner (a99484d2d55e7850d) done: 13 tasks in set `kr` (Naver Map 4, Naver Shopping 4,
  Naver search 2, Kakao Map, Yes24, Gmarket), runner changes (`--set kr` default, `--image`,
  blocked counted on its own per site, load limit per host, `--profile-volume`), selftest
  70/70. Trials (n=1, `:realsite`): 7 pass, Naver Shopping and Gmarket (Cloudflare) blocked,
  4 not run on purpose. Findings: `docs/process/notes/m3/real-sites.md` (table at the top). Not
  verified: the prepared-profile flow by a person, the three unrun shopping tasks (their
  address markers are guesses), agent-browser on `kr`.
- **Handoff to the reader fixer (R1 driver fixer a558115dec294365e), sent 11:27: reading-side
  problems from real pages.** Files: in nb-driver only `tree.rs`, `roles.rs`, `render.rs`,
  `find.rs`, `snapshot.rs` and the extract module, plus new pages under `fixtures/real/`.
  Not `page.js`, `element.rs`, `steps.rs`, `dispatch.rs`, `model.rs`, `plan.rs`,
  `policy.rs`, `lib.rs`: the control builder is changing those in the R2 fix round at the
  same time; what needs them is written down for it, not edited. Items, by the letters of
  real-sites.md: A, C with T2, N, H, D, I, G, P, F, L, R, T3, the `find` half of 4, K
  (check only). Rulings:
  - A and C: what a person reads in the panel (labels, phone, address, hours) must be in the
    viewport outline and in `extract text`; text inside buttons and links is text.
  - N: nobody gets past a bot check, and the outline must say so. When the page is a block
    page or bot check (main document answered 403, 429 or 503 with a challenge marker; a
    known challenge title or text such as Cloudflare's or Naver's; a challenge frame of
    Cloudflare Turnstile, reCAPTCHA or hCaptcha in view) the result carries one line saying
    it looks like a bot check or block page, that it is for a person, and to call
    `request_help`. Elements inside a challenge frame are written without refs. Keep the
    markers in one table with a test page each; false alarms on pages that only carry an
    invisible reCAPTCHA badge must not happen.
  - H: the outline after a step shows the page as it is when the result is made.
  - I: an ad is marked on the item's own line; name, badges and category are not fused.
  - P: a collapsed select prints its value and the count of options; `extract form` lists
    them.
  - R: hints never carry file names or generated ids.
  - T3: unnamed images that only draw the map are not lines of the interactive mode.
  Measure outline sizes before and after on the pages of real-sites.md from fixtures, not by
  loading the real sites again beyond a handful of loads; no sign-in; never past a block.
- For the control builder, added to its R2 list: J (`fill` ok, page never sees the text,
  Yes24), T1 (a click renames the search box and the next `fill` is `stale_ref`), T4
  (`until` watches the first tab after a popup), `display: contents` targets.
- For the harness part 3: Q (a JSON step error names a column of a text the caller never
  sent), e2e cases for the five Naver Map fixes (`m2-control.md` "Real-site fixes").
- 11:28: all five messages delivered. Running: G a89d801ce9173a555, L a3267548787730f22,
  D aa6bb579f706ab472, reader fixer a558115dec294365e, harness aa2d8a1e475d1aeab (part 2;
  the heads-up is queued for its next tool round). Done and idle: QA owner
  a99484d2d55e7850d, the four R2 reviewers.
  Next, in order: fixers report -> harness part 3 -> my gate (m2.sh) and the viewer in the
  browser pane -> checkpoint m2.tgz -> doc pass (Opus xhigh) -> QA owner runs the measured
  Haiku batches on set `kr` (n=3) and agent-browser on the same tasks -> M4.
  For the user at the end: Naver Shopping and Gmarket are blocked for this browser; a
  person passing Naver's check once through the live view on a kept profile is the designed
  way and has not been tried.

## 11:55 — harness part 2 done; three additions to the fix round

- Harness (aa2d8a1e475d1aeab) part 2 done, on its snapshot of the tree as of 10:31 (not the
  moving checkout): e2e 132 of 132 (122 main, 4 restart, 6 settings phase), smoke pass,
  clippy clean, `cargo test --workspace` 446 pass. Openbox `Frame` context deleted (a left
  click through the live view focuses a field). CLI commands, MCP changes, 24 new e2e
  cases, a settings phase in `dev/e2e.sh`. Not verified by it: amd64 image, CLI over
  `--tcp` from the host, real MCP clients' timeouts in `request_help`, the viewer in a real
  browser, `cargo deny`. Report: `docs/process/notes/m2/m2-harness.md`.
- **Additions to the fix round, sent 11:55 (each owner reads this entry):**
  - **D:** `ApprovalResponse` and `LiveTokenResponse` in nb-api print the token in their
    `Debug` output (it reached a scratch log of the harness once): no `Debug` of a type
    that holds a token prints it. Add `GET /v1/approvals` (control scope): the waiting
    approvals with their facts, so a view that opens late can show them; G supplies the
    listing. A take that names a live token id nobody holds answers 400; L supplies the
    lookup. The route table says that an approved, unused id can be approved again.
  - **G:** a listing of pending approvals (id, facts, made at, expires) for D's route.
  - **L:** a lookup of a live token by id for D. Korean paste: text a person pastes through
    the live view arrives garbled outside Latin-1. Fix it if it stays contained: accept the
    extended clipboard from the person towards the browser only (UTF-8), nothing from the
    browser to the person; prove with "붙여넣은 글". If the filter cannot stay simple, leave
    it and write the limit down.

## 11:59 — guard fixer done

- G (a89d801ce9173a555) done: all its rulings plus the pending listing. Notes
  `docs/process/notes/review-2/r2-fix-guard.md`. My own run: `cargo test -p nb-guard` 72 pass, clippy clean.
  Its numbers: table 230 -> 312 rows (55 of the new rows fail on the old code); on the new
  table the old code had precision 109/116 and recall 109/164, the new code 158/159 and
  158/162. Cost of an unguarded click 15.5 -> 8.5 us, 8-step fill batch 13 -> 0.04 us.
  Rulings 7 and 19 needed no guard code (D's side). Nothing ran against a real page; every
  claim rests on facts built in tests until D fills them.
- Rulings on its open points: `Throttled` (more than 16 new approvals a minute) answers
  HTTP 429 with code `busy`; radios never judged: accepted; check and select not judged
  inside a form that has a submit button: accepted.
- Token-printing `Debug` types on D's side per G: `ActArgs`, `StepSite`,
  `ApprovalResponse`, `LiveTokenResponse`.

## 12:31 — live fixer done

- L (a3267548787730f22) done: notes `docs/process/notes/review-2/r2-fix-live.md` ("For D" inside). My own
  run: `cargo test -p nb-live` 43 + 10 pass. Done with container proofs: Chromium policy
  (no fullscreen; `file://`, `view-source:`, `devtools://`, `chrome://` blocked except
  newtab, policy, sandbox, top-chrome; no extension install), token in
  `Sec-WebSocket-Protocol` as `live-token.<hex>` (query form answers 401), one connection
  per controller token and two per viewer token (viewers at most 7 of 8), connections close
  with 1008 at expiry unless the token holds control, `LiveTokens::revoke`, clipboard wiped
  at hand-back, quality and compression caps, noVNC hash test, ETag, at most 16 agent calls
  in flight on TCP (the 17th gets 503 with `Retry-After: 1`), `LiveTokens::info(id)`,
  Korean paste through the extended clipboard towards the browser only ("붙여넣은 글"
  arrives whole).
- Rulings: `DeveloperToolsAvailability: 2` is not set (it stops the driver from opening
  and attaching tabs); blocking `devtools://` stands in for it: accepted. Pointer lock has
  no policy in Chromium 156: limit, written down.
- For D (sent 12:31): the `DELETE /v1/live-tokens/{id}` route, and control handed back when
  the revoked token holds it; 400 when `info(id)` finds nothing or the id is a viewer's; a
  `busy` error code in nb-api for the agent scope's 503 and for the approvals throttle;
  and when the holding token has expired and its last connection closes, control goes back
  at once (ended `left`), since nobody can type or hand back with that link.
- For harness part 3: two e2e cases change
  (`eight_live_connections_share_the_display_and_a_ninth_is_refused`,
  `live_tokens_expire_and_the_log_keeps_none`); smoke and e2e must run under the new policy.
- For the doc pass: `docs/design.md` lines 659, 672, 791 (token in the address, connections
  outliving expiry).

## 12:52 — reader fixer done; four blockers to D

- Reader fixer (a558115dec294365e) done: report `docs/process/notes/m3/real-sites-fixes-reading.md`.
  Fixed in its files: A, C/T2, D, I, P, L, R, T3, the find half of 4; N as one table of ten
  challenge markers with a fixture each (a match adds a `[note]` line and nothing inside a
  check frame has a ref; no note on the invisible reCAPTCHA badge page or 25 ordinary
  recordings). Its numbers on fixtures: place panel `extract text` 293 -> 1,638 characters
  (the facts were missing before), interactive 8,990 -> 6,828; collapsed selects 1,624 ->
  720. `cargo test -p nb-driver` 156 pass. e2e on its image: main 115 of 122 (one failure
  its own hint case, six in dialogs, help, trace, live: the moving tree). Image
  `localhost/budeul-browser:reader` and `target/reader/` are left.
- **Handoff to D (aa6bb579f706ab472), sent 12:52: four blockers from the reader's report,
  section 1, with my rulings:**
  1. `stale_ref` on every element whose name got a gap (`Seen::renamed` in `element.rs`
     compares names exactly; the same comparison below it would drop the name the guard
     sees). This breaks clicks on Naver Map: first of all. Compare names with white space
     and the ` · ` separator ignored, in both places, with a test.
  2. H, the result shows the page from before the change: a same-document navigation
     (`Page.navigatedWithinDocument`) and requests the step started count as activity, and
     the wait runs until they end and the page is quiet, inside the existing cap. A step
     after which nothing at all was seen in the first window says so on its line ("no
     change seen yet"), so the model knows to look again. Fixture: `real/late-route.html`.
  3. N outside the outline: the main document's HTTP status goes into the challenge test
     (403, 429, 503 together with a marker). While `Tree::check()` reports a check, `press`,
     `type`, `fill` and `click` are refused with a new error code `bot_check` whose text
     says the page is a bot check or block page, that a person has to do it, and to call
     `request_help` or go elsewhere; navigation steps and `snapshot` still work. Every ref
     stays removed on such a page, harmless links too.
  4. A click on a target inside an `overflow: hidden` box scrolls that box (402 px on
     `real/place-panel.html`) and leaves it scrolled after failing: bringing a target into
     view moves only boxes a person can scroll, and a failed step leaves no scroll behind.
- For harness part 3, from the reader: names carry ` · ` between parts drawn apart (`find`
  and `until` accept both forms); a closed select prints `options=N`; `[not shown]`
  controls leave the viewport mode; `listitem ad`; a text match in `find` names its holder
  without a ref of its own; `extract text` includes button and link text; hints are words
  (`unnamed::unnamed_controls_carry_hints_and_still_work` expects `hint="heart"` and
  `hint="share"`).
- Limits the reader wrote down: words still run together inside a long route button's name;
  a text run that wraps defeats the gap test; only Gmarket's Cloudflare page was seen for
  real among the bot checks.

## 13:06 — user: move the control and driver fixing from Fable to Opus

- User, after I listed who runs on what: "넘기자". From here every subagent is Opus 5.5
  xhigh; Fable stays only as this coordinating session. A Fable subagent again only if an
  Opus fixer is stuck on a cause (races, timing) and I say so to the user.
- **Handoff to D (aa6bb579f706ab472, Fable), sent 13:06: stop at the next clean point.**
  1. Finish only the item you are in the middle of; start no new one.
  2. Leave the tree compiling: `cargo check --workspace --all-targets` and
     `cargo test -p nb-driver -p nb-daemon -p nb-api` pass, fmt clean. If a half-done change
     cannot be finished in a few minutes, take it out again and say so.
  3. In `m2-control.md`, section "R2 fixes", write a table of every item you were given
     (control findings, wiring findings, guard rows of owner D, real-site J, T1, T4,
     `display: contents`, the 11:55 additions, the four items from the live fixer, the four
     blockers from the reader): done and how proved, half done and what remains, or not
     started. Add what you learned that the next person needs (causes found, traps, where
     the code for each item lives).
  4. Remove your containers, volumes and secrets. Then report and stop.
- When it reports: two Opus xhigh fixers on disjoint crates, briefed from that table:
  **driver fixer** (`crates/nb-driver`: the reader's four blockers first, then guard facts
  and the input items) and **daemon fixer** (`crates/nb-daemon`, `crates/nb-api`: control
  findings, trace, routes, error codes). Then harness part 3 (Opus, as before), my gate.
- **Handoff to the harness (aa2d8a1e475d1aeab, Opus), part 3a, sent 13:06.** Work on the live
  checkout from now on, not the 10:31 snapshot. D is stopping at a clean point; until an
  entry here says "D stopped", the tree may not compile: write test code first, build after.
  1. Live view changes, from `docs/process/notes/review-2/r2-fix-live.md` (wire changes and the two cases it
     names): the token in `Sec-WebSocket-Protocol` and 401 for the query form; one
     connection per controller token, two per viewer token; connections closed with 1008 at
     expiry; the clipboard empty for the agent after a hand-back; a Korean paste arriving
     whole; the agent scope's limit of 16 calls on TCP with the control scope and
     `/healthz` still answering.
  2. Chromium policy: fullscreen refused, `file://` and `view-source:` blocked, checked from
     the driver's side and through the live view. `dev/smoke.sh` and e2e pass under it.
  3. Reading-side output changes, from `docs/process/notes/m3/real-sites-fixes-reading.md` ("Output
     changes others must follow"), the hint case it names, and cases for the pages under
     `fixtures/real/`: the five Naver Map fixes (`m2-control.md`, "Real-site fixes") and the
     reader's pages, the challenge pages among them (the `[note]` line, no refs inside a
     check frame, no note on the invisible badge page).
  4. Finding Q of `real-sites.md` (a JSON step error names a column of a text the caller
     never sent).
  Part 3b follows when the driver and daemon fixers report (control, guard, trace, the
  `bot_check` and `busy` codes): do not write those cases yet.

## 13:14 — D stopped (the tree compiles); Opus closer and harness part 3b

- **D stopped.** Control builder (aa6bb579f706ab472, Fable) stopped at 13:13 as asked. Its
  account: `m2-control.md`, section "R2 fixes": 44 items, 40 done, 3 half (G9 opener and
  dialog-in-frame have code but no test or browser run; B2 = finding H, the `page.js` part
  never ran in a browser; B3 = bot checks, nothing ran in a browser, `preflight` and
  `upload` not covered), 1 not started (B4, the scroll of an `overflow: hidden` box). On
  the checkout at 13:13: fmt clean, `cargo check --workspace --all-targets` passes, tests of
  nb-driver 163, nb-daemon 108, nb-api 48 pass, clippy clean. Not run on the final tree:
  `cargo test --workspace`, taplo, deny, both musl builds, e2e. No browser run of B1 to B3,
  and W2, W3, W5, W6, W8, G13, G8 inner node, G17, A2, A3, A4, L1, L2, L4 are proved by
  tests only. Measurements not repeated (each `fill` sends two more key events now).
  New on the wire: `GET /v1/approvals`, `DELETE /v1/live-tokens/{id}`, codes `busy` and
  `bot_check`, receipt `no_change`, control reasons `left` and `revoked`. It edited two
  lines each in `gate.rs` and `http/access.rs` (allowed by the live notes) and small things
  in `tree.rs`. Proof scripts stay in `scratchpad/control/` (`g1.py` to `g5.py`).
- Rulings on its open points: under a bot check `preflight` answers the same refusal and
  `upload` is refused too; a block text written into a page after its last capture is a
  limit, written down; the status marker stays `cf-mitigated: challenge` with 403, 429 or
  503, the outline's marker table covers the rest.
- **Closer (new agent, Opus 5.5 xhigh), started 13:14**, owns nb-driver, nb-daemon, nb-api:
  browser proofs of B1, B2, B3 and the rest of G9, fix what fails; B4; the rulings above;
  the tests-only items on Chromium where a script can reach; measurements; the gates;
  a handful of real-site loads for B1, T1, H (Naver Map) and T4 (Kakao Map). Notes:
  `docs/process/notes/review-2/r2-closer.md`. Container names `budeul-browser-closer*`, port 17322, image
  tag `localhost/budeul-browser:closer`, `CARGO_TARGET_DIR=target/closer`.
- **Harness part 3b, sent 13:14** (queued behind 3a): e2e for the control, wiring and guard
  items of "R2 fixes" (the tests-only list above first), the new routes, codes, receipt and
  reasons in the CLI and in the MCP tool descriptions, `fixtures/README.md`.
- 13:14: running: closer a156415d1e7cede0b (Opus xhigh, notes `docs/process/notes/review-2/r2-closer.md`) and
  harness aa2d8a1e475d1aeab (Opus xhigh, part 3a, then 3b queued). Everyone else is done.
  When both report: my gate (copy `scratchpad/verify/m1.sh` to `m2.sh`, add
  `--no-fail-fast`), the viewer page in the browser pane, checkpoint `m2.tgz`; then the doc
  pass (Opus xhigh: design.md and implementation-plan.md for M2, R2, the real-site work, the
  new routes and codes), the measured Haiku runs on set `kr` by the QA owner
  (a99484d2d55e7850d, Opus), M4.

## 14:01 — harness part 3 done; two items to the closer

- Harness (aa2d8a1e475d1aeab) part 3a and 3b done on the tree as of 13:43 (image `:harness`
  95b0b3a93d75, with the closer's nb-driver changes up to 13:41): `dev/e2e.sh` 162 of 163
  (main 152 of 153, restart 4, settings 6), `dev/smoke.sh` 56 of 56. New CLI commands
  `approvals` and `live-token revoke`; fixture server `/challenge?status=`. Unit tests only,
  no e2e possible: G13, W3, W5, W6, the shutdown half of W8. Report: `m2-harness.md`,
  section "Part 3"; logs `scratchpad/e2e-final.log`, `e2e-hover-1.log`, `e2e-hover-2.log`.
- **Handoff to the closer (a156415d1e7cede0b), sent 14:01:**
  1. `selects::hover_opens_a_menu_whose_links_then_appear` fails now and then since the
     13:38 to 13:41 changes (it passed in every run before, the last at 13:27):
     `click` on link "가전" answers `not_visible` "has no area to click", the status line
     says the menu closed. The harness's reading, not proved: the click scrolls the page to
     bring the link into view, the menu leaves the pointer, the page closes it. It points
     at the new scrolling in `page.js` (B4). Ruling: a target that is already in view is
     not scrolled at all; when a scroll is needed and the pointer rests on something from
     an earlier `hover`, the result must not be a closed menu without saying so. The case
     must pass 20 of 20.
  2. The MCP tool descriptions in `crates/nb-api/src/schema.rs` do not mention `busy`,
     `bot_check`, "no change seen yet", `options=N`, the ` · ` mark, `[not shown]` or the
     bot-check note. The harness's wording is in `m2-harness.md`, "For the other sides":
     put it in, short; every word there is paid for in each model call.
  3. Preflight answers `allowed` on a page that is a check while `act` refuses: already
     ruled (same refusal); the harness's case prints what preflight says and will show it.

## 14:34 — closer done; one small change back to it; doc pass started

- Closer (a156415d1e7cede0b, Opus) done: notes `docs/process/notes/review-2/r2-closer.md`. Proved on
  Chromium: B1, B2, B3 (preflight too, 409 `bot_check`), G9, B4, G8 (act), G17, A2, A3, A4,
  L1, L2, L4, W2, W3, W5, W8 (cancel half). On real pages: B1, H, T1 on Naver Map, T4 on
  Kakao Map, no block met. Unit tests only: W6, W8's shutdown half. No upload step exists.
  The hover-menu regression was its B4 scrolling (a partly visible target was scrolled to
  the middle): a target with any part in view is no longer scrolled; that case 20 of 20.
  Found and fixed beyond the brief: G13 had a real gap (the check came before the mouse
  move; a cover that appears on `mousemove` took the click): the click is looked at again
  once the mouse is there. Its gates on the final tree: fmt, taplo, clippy, deny clean;
  `cargo test --workspace --no-fail-fast` 559 pass; both musl builds. e2e against its
  container: main 152 of 153 (`live::the_clipboard_goes_in_and_never_out` failed once after
  the long run on the same container, 10 of 10 on a fresh one), restart 4, settings 6.
  Measurements (n=20, median): click 320 ms trace off, 363 on (was 315 and 360.5); 8 fills
  362 off, 405.5 on (was 355 and 401.5).
- Rulings on its three questions: (1) preflight says `allowed` on a card whose inner button
  the act then stops: limit, written down (the act is the safe side). (2) A cover that
  appears under the pointer after the move: the step answers `obscured` and names the
  cover, as for any cover, not `page_changed`; the cover is never clicked; the result's
  outline shows the page with the pointer there, so the cover's own ref can be used. Sent
  back to the closer 14:34. (3) `GET /v1/screenshot` answers on strict origins: meant (a
  person asks for it, it is not stored, and it is refused while a person holds the
  browser); the documents say so.
- **Doc pass 3 (doc writer a1b68b0766638d17d, Opus xhigh), sent 14:34:** `docs/design.md`
  and `docs/process/implementation-plan.md` brought in line with M2 as built, the R2 fix round, the
  real-site work and the QA rebase. Sources: `m2-control.md` (routes; "R2 fixes"),
  `r2-fix-plan.md`, `r2-fix-guard.md`, `r2-fix-live.md` (also design lines 659, 672, 791),
  `real-sites.md`, `real-sites-fixes-reading.md`, `r2-closer.md`, `m2-harness.md` "Part 3",
  `qa/README.md`, and the rulings in this file from "user direction on QA" on. Must be in
  the documents: QA is judged on real Korean pages (set `kr`); bot checks are never passed,
  the result says so and a person does them through the live view; Naver Shopping and
  Gmarket block this browser, with what the browser shows of itself (`navigator.webdriver`
  present, SwiftShader renderer, Linux user agent, new profile) and the open policy
  decision that belongs to the owner; approvals cover the values sent; the limits of
  preflight; the codes `denied_by_policy`, `busy`, `bot_check` and the receipt `no_change`;
  the live view as built (token in `Sec-WebSocket-Protocol`, caps, expiry, revoke,
  clipboard, Korean paste, Chromium policy); trace pictures rule; in-memory control state;
  adapters' timeouts for `request_help`; every limit the fixers wrote down; what is not
  verified. No code, no `AGENTS.md`, no `fixtures/README.md`, no `qa/`.
- Next for me when the closer reports: the gate (`scratchpad/verify/m2.sh`), the viewer in
  the browser pane, checkpoint `m2.tgz`.

## 14:42 — the user signs in to Naver through the live view

- User, about 14:40: "라이브 뷰로 네이버에 한 번 로그인해줄께".
- Container `budeul-browser-naver` from `:harness` (95b0b3a93d75), profile on the volume
  `budeul-browser-naver-profile`, published on 127.0.0.1:17330 only, `BUDEUL_BROWSER_TRACE=0`.
  Scripts in `scratchpad/live/`: `start.sh [tag]` (replaces the container, keeps the
  volume), `open-live.sh` (the user runs it: a one-hour controller link opened with `open`,
  token never printed), `check.sh` (my own look with a 120 s viewer token). Tokens file
  `scratchpad/live/naver-tokens.env` (0600).
- My look at the viewer in the browser pane: connected, the header says "The agent drives;
  your input is not sent" and the remote Chromium shows Naver's sign-in page; no console
  errors; the address lost its `#token=` at once. So the viewer works in a real browser as
  a viewer; the controller's buttons ("Take control", "Hand back") are the user's to try.
- The agent's browser is on `nid.naver.com/nidlogin.login?url=…shopping.naver.com/ns/home`.
- **From the moment the user signs in, the volume `budeul-browser-naver-profile` holds
  their Naver session: never remove it, copy it or start runs on it without asking them.**
- After they hand back: one `snapshot`, then Naver Shopping home and one search with the
  agent's tools, a handful of loads; report what the page gives. No QA batch on that
  profile until the user says so.
- 14:46: the user opened the live view (controller token 2), took control at 14:43:29 and
  said the sign-in is done, but the state still says `human, held by owner`: no release
  yet. `snapshot` was refused `human_in_control`, as it must be. I did not release from
  the control side; asked the user to press "Hand back" (or to say that I should).
  Seen without reading the page (state and log only): tab 1 is on
  `shopping.naver.com/ns/home`; a second tab is on `www.google.com/sorry/…`, Google's
  unusual-traffic check, after a search typed into the address bar. **Finding to confirm
  with the user: the query in that address is Korean as separate jamo, so Korean typed
  through the live view seems to arrive uncomposed** (the builder's check sent whole
  syllables as keysyms; a person's IME does not). If confirmed: live fixer (Opus), high,
  because every Korean user types names and addresses.

## 14:51 — Naver Shopping opens on the signed-in profile; closer finished; my gate started

- The user pressed "Hand back" (release logged 14:50:36; the button works; they held the
  browser 7 min 7 s). The first result afterwards began with the `[control]` line.
- **Naver Shopping on the signed-in profile, agent tools, three loads:** the home page is
  the normal "네이버+ 스토어" page (a promotion sheet in a dialog, closed with its "닫기");
  a search from the home page's field opened
  `search.shopping.naver.com/ns/search?query=…` with products and prices; and the address
  that was blocked this morning (`/search/all?query=…`) now opens "네이버 가격비교" with the
  sort buttons (네이버 랭킹순, 낮은 가격순, 리뷰 많은순). No block page, no CAPTCHA, no
  `[note]`. So a profile a person signed in on is let in, with `navigator.webdriver` still
  present. Not known: whether the user had to pass a CAPTCHA, and whether it stays open
  over time or under more load. Outputs are in `scratchpad/naver-probe/` (0600; they may
  hold account details: never quote them).
- Small finding: `hint="_gnb_inner_Pfa-X"` (a class name as a hint) on Naver Shopping's
  header in the 13:43 image; check on the final image, then to a fixer if still there.
- Closer (a156415d1e7cede0b) finished the ruling: a cover under the pointer answers
  `obscured` and is named; `page_changed` only for a gone or replaced target. Its numbers:
  nb-driver 169 tests pass, e2e main 153 of 153 on a fresh container, the hover case 10 of
  10. Accepted, the unreturned scroll for a cover found after the move too.
- My gate runs now: `scratchpad/verify/m2.sh` -> `m2.log` (fmt, taplo, clippy, tests with
  `--no-fail-fast`, deny, shellcheck, both musl builds, `dev/e2e.sh`, `dev/smoke.sh`).
- Asked the user: may the Haiku runs of the four Naver Shopping tasks use the signed-in
  profile (the runner copies it into each run's own volume)? Nothing runs on it until they
  answer. Also still open with them: Korean typed through the live view as separate jamo.
- 14:53: **the user allowed it ("돌려도 됨"): the Haiku runs of the four Naver Shopping
  tasks may use the signed-in profile.** Scope of that yes: those four tasks, through the
  runner's `--profile-volume` copies, copies removed after each run. Nothing else on that
  profile without asking again. My limits on top: shopping tasks n=1 each in the first pass
  (the address and the account are the user's; the runner's limit is 20 loads an hour per
  shopping site), the other `kr` tasks n=3; never press buy, pay or order; stop the
  `budeul-browser-naver` container cleanly before the profile is copied, and leave the
  volume as it is. Start after my gate passes, on the image the gate built, tagged
  `localhost/budeul-browser:m2`.

## 15:09 — my M2 gate passed; checkpoint m2.tgz; measured QA, M4 and Korean typing sent

- **My gate on the final tree (14:51 to 15:07, `scratchpad/verify/m2.log`): all green.**
  fmt, taplo, clippy `-D warnings`, `cargo deny check`, shellcheck; `cargo test --workspace
  --no-fail-fast` 559 passed, 0 failed; musl release builds for arm64 and amd64 (daemon
  4,871,736 bytes, CLI 2,078,096 bytes on arm64); `dev/e2e.sh` 153 main + 4 restart + 6
  settings = 163 of 163; `dev/smoke.sh` all checks passed. Nothing of the gate left behind.
- Checkpoint `.dev-notes/checkpoints/m2.tgz` (2.0 MB). Image `localhost/budeul-browser:m2`
  = `:dev` 35d5c60d5847, the one the gate built. Tags `:realsite`, `:reader`, `:harness`
  removed. `budeul-browser-naver` stopped cleanly and removed; **the volume
  `budeul-browser-naver-profile` (the user's Naver session) is kept and belongs to them.**
- User, 15:08: "정리하고 기존 작업 계속 진행해".
- **Handoff to the QA owner (a99484d2d55e7850d, Opus), sent 15:09: the measured runs.**
  Image `--image m2` (or the full tag, as your option takes it). Haiku 5.5 as before, one
  run at a time, nothing else heavy runs on the machine meanwhile.
  1. Set `kr`, budeul-browser: the nine tasks that are not Naver Shopping, n=3
     (`gmarket-search` n=1: blocked is a result, keep the load off it).
  2. The four Naver Shopping tasks, n=1 each, with
     `--profile-volume budeul-browser-naver-profile`. The user signed in there through the
     live view and allowed exactly this ("돌려도 됨"): these four tasks, through the runner's
     copies, copies removed after each run. The source volume is never mounted, changed or
     removed; no container is running on it now. On the signed-in profile this afternoon
     the home page, a search and `/search/all?query=…` opened without a block. Check the
     three tasks whose address markers were guesses against the real pages first (a
     handful of loads), fix the tasks, then run. Never press buy, pay or order; if a block
     page or CAPTCHA comes, stop Naver Shopping and report.
  3. Sets `fixture` (with `--include-needs M2`) and `global`, budeul-browser, n=3.
  4. agent-browser on set `kr` without the shopping tasks, n=3, for comparison (it cannot
     use the profile; say so in the table).
  5. Transcripts of the shopping runs may hold the user's account name: they stay in the
     git-ignored results, and nothing from them that names a person or an account goes
     into notes, tables or your report.
  Report: the summary tables per set and tool (success, blocked, medians of model
  responses, tool calls, result characters, tokens, wall time, cost), every failed run
  with its cause from the transcript (product bug, model mistake, or task and check
  problem), new product findings appended to `real-sites.md`, the comparison with
  agent-browser, total cost, and what was not run or not verified. Write "QA measured runs
  done" as a line in `docs/process/notes/m3/qa-notes.md` and tell me; others wait for it before they run e2e.
- **Handoff to the harness (aa2d8a1e475d1aeab, Opus), sent 15:09: M4.** While the QA runs
  measure, no build, e2e or smoke: static work only, until I say the runs are done.
  1. `deploy/k8s/`: example manifests for one pod per agent instance (StatefulSet with a
     claim for `/data`, `emptyDir` at `/run` and for `/dev/shm`, tokens from a Secret as
     files, probes on `/healthz` and readiness, a grace period above the stop budget,
     requests and limits from the smoke's measured memory with headroom, a non-root
     security context with the default seccomp profile, a Service, and a NetworkPolicy that
     lets the browser out to the internet but not to private ranges and lets only the app's
     namespace in). A note on TLS in front and clear text inside the cluster. Validate
     offline with what is installed (`kubectl --dry-run=client`, kubeconform or a YAML
     parse) and say which.
  2. `README.md` (plain Korean, like `docs/`): what it is, how to build and run, the five
     tools by example, how a person opens the live view and signs in, how an approval goes,
     the settings table, security notes, limits, what happens at bot checks, where QA is.
  3. `dev/live.sh`: opens the live view of the dev container for a person (viewer or
     controller, token never printed; my scratch version is `scratchpad/live/open-live.sh`),
     documented in `AGENTS.md`.
  4. Dead files and stale mentions (old setting names, `ALLOW_PRIVATE`, removed routes) in
     `dev/`, `AGENTS.md`, `fixtures/README.md`.
- **Handoff to the live fixer (a3267548787730f22, Opus), sent 15:09: Korean typed through
  the live view arrives as separate jamo.** Evidence: after the user typed a Korean search
  into the remote address bar through the viewer (Chrome on macOS, Korean input method),
  the address held the word as single jamo, nine of them, not three syllables. Typed keys
  go as one keysym per key press; the browser on the person's side composes the syllable
  itself and noVNC does not send the composed text. Wanted: in the built-in viewer, text a
  person composes with an input method reaches the remote browser as the composed
  characters (Unicode keysyms), with plain typing, shortcuts and the role checks as they
  are. Prove it with composition events in a test and say what could not be proved without
  a person typing; the user will try it afterwards. Stay in `crates/nb-live`; light builds
  only while QA measures; notes appended to `r2-fix-live.md`.

## 15:19 — doc pass 3 in; seccomp ruling; two notes sent

- Doc writer `a1b68b0766638d17d` finished doc pass 3: `docs/design.md` 1,470 lines,
  `docs/process/implementation-plan.md` 416 lines. My spot checks against the code agree: the 28
  error codes of design §4.9 are the 28 names of `crates/nb-api/src/error.rs` (same set),
  `approved_by` 80 characters (`http/review.rs`), the 30 s grace of a dropped
  `request_help` (`http/help.rs` `RETRY_GRACE`), no Mermaid in either file.
- **Ruling (seccomp, the doc writer's contradiction 14):** design §10 stands. My 15:09
  M4 handoff said "default seccomp profile"; that wording was wrong. The example manifest
  sets no seccomp profile (Unconfined on K3s, where the kubelet does not run with
  `--seccomp-default`) and ships the Localhost profile as the hardened component. The
  harness had already built it this way (`deploy/k8s/agent/statefulset.yaml`,
  `deploy/k8s/seccomp/`). The `[열림]` mark on the M4 item of the plan is to be closed
  in the last doc pass (doc pass 4, after QA, M4 and the Korean typing fix are in).
- **Note to the QA owner (qa/README.md lines 126 and 167):** the text says no sign-in
  "also not on a prepared profile" and "Do not sign in". What holds now: an agent never
  signs in. A prepared profile may hold a sign-in that the owner did by hand through the
  live view; runs on copies of such a profile need the owner's permission, given per
  scope (today: the four Naver Shopping tasks only). To be corrected in qa/README.md
  after the measured runs, not during them.
- Still running: QA owner `a99484d2d55e7850d` (measured runs), harness
  `aa2d8a1e475d1aeab` (M4), live fixer `a3267548787730f22` (Korean typing).
- Left for doc pass 4: QA numbers, M4 results (what validated the manifests), the Korean
  typing fix and what the user saw, the seccomp ruling above, final gate numbers.

## 15:27 — M4 static work in and checked by me

- Harness `aa2d8a1e475d1aeab` reported M4 (notes: `docs/process/notes/m4/m4-harness.md`). New:
  `deploy/k8s/` (kustomize: namespace + NetworkPolicy, agent StatefulSet + Service,
  example instance `agents/a1`, `seccomp/` with two Localhost profiles and
  `convert.py`), `dev/live.sh`, `dev/k8s-check.sh`, `README.md` in Korean.
- My checks: `shellcheck -x dev/live.sh dev/k8s-check.sh` rc 0; `dev/k8s-check.sh`
  "all checks passed"; I read the StatefulSet, Service, NetworkPolicy, the instance
  kustomization, `dev/live.sh` and the whole README. README facts I compared with the
  code and found right: language default `ko`, live token default 10 min and at most
  1 h, the four allowed `chrome://` pages, `--disable-dev-shm-usage`.
- Not run anywhere, as the harness says: the manifests on a cluster, either seccomp
  profile (also not under podman), `dev/live.sh` against a real container, amd64.
- **To do when QA says "QA measured runs done"** (in this order, all by me unless noted):
  1. Try the arm64 seccomp profile once under podman: the `:m2` image with
     `--cap-drop=all --security-opt seccomp=deploy/k8s/seccomp/budeul-browser-arm64.json`,
     read `chrome://sandbox` the way smoke does. A scratch container and volume of this
     project only, removed afterwards.
  2. Try `dev/live.sh --no-open` against `budeul-browser-dev` (does it make the page;
     never print the page's content), then remove the page.
  3. After the live fixer's Korean typing change: gate again (`scratchpad/verify/m2.sh`),
     new image tag, checkpoint, then ask the user to type Korean in the live view.
  4. Doc pass 4 (Opus xhigh): QA numbers, M4 results, typing fix, seccomp ruling.

## 15:29 — Korean typing fix in and checked; paste in the built-in viewer sent to the live fixer

- Live fixer `a3267548787730f22` reported the Korean (input method) fix: viewer only
  (`crates/nb-live/viewer/{ime.js,viewer.js,index.html,viewer.css}`, `src/viewer.rs`,
  `examples/probe.rs`, `tests/viewer/ime.test.mjs`). Keys go through a hidden textarea;
  `ime.js` holds back the input method's key presses and types what it commits as Unicode
  keysyms, at most 16 new characters per 150 ms (Xvnc has 19 free key codes).
- My checks: `node --test crates/nb-live/tests/viewer/ime.test.mjs` 9 of 9 (Node 26.7);
  I read `ime.js` and `viewer.js`. Not yet: gate, image, the user's own typing.
- **The Node test is not run by cargo: it has to be added to the gate** (my
  `scratchpad/verify` script and the verification list in AGENTS.md).
- **Found while reading:** the built-in viewer has no paste at all (before and after this
  fix): no call of `rfb.clipboardPasteFrom`. The relay passes the extended clipboard
  towards the browser (proved with the probe), but a person at the built-in page cannot
  paste. README says pasted Korean arrives whole; true on the wire, not from this page.
  It matters for the goal: a person signing in pastes a password from a password manager.
- **Handoff to the live fixer (same agent, Opus 5.5 xhigh), sent now:** paste in the
  built-in viewer. While the person holds input, Cmd+V (macOS) or Ctrl+V in the page:
  the browser's own `paste` event on the hidden field gives the text
  (`clipboardData.getData('text/plain')`), the viewer announces it with
  `rfb.clipboardPasteFrom(text)` and then sends the remote paste keys (Ctrl+V), in order
  with all other keys (through `KeySender`), with whatever modifier the person still holds
  handled so that the remote sees a plain Ctrl+V. Text over the relay's 64 KiB limit is
  refused with a line in the notice area, not cut. Nothing in the other direction (copy
  stays shut). A viewer role and a person who does not hold input paste nothing. The text
  is never logged. Proof: Node tests for the event sequences, and a container run with the
  real viewer as before (Korean text and a 64-character random string arrive whole; over
  selected text; viewer role sends nothing). Stay in `crates/nb-live`; light builds and
  one small container only while QA measures; notes appended to `r2-fix-live.md`. Report
  what a person has to try.

## 15:49 — paste in the built-in viewer in and checked

- Live fixer `a3267548787730f22` reported paste: `crates/nb-live/viewer/paste.js` (new),
  `ime.js` (`KeySender` tracks held modifiers, `paste()` in key order), `viewer.js`
  (wiring, drops noVNC's `_clipboardText` once provided, at hand-back and disconnect),
  `src/viewer.rs` (serves paste.js), `tests/viewer/paste.test.mjs`.
- My checks: `node --test crates/nb-live/tests/viewer/*.test.mjs` 23 of 23; I read
  paste.js and the paste sequence in `KeySender`. Limit 63.5 KiB of text; over it a line
  in the notice area. Cmd+V on a Mac, Ctrl+V elsewhere; Control+V on a Mac still pastes the
  remote's own clipboard. Copy out stays shut. A middle click in the remote also pastes
  the person's text (Xvnc takes PRIMARY too).
- Not proved without a person: a real Cmd+V on a real Mac (Chrome, Safari, Firefox), Cmd+V
  in the middle of a Korean syllable, an image-only clipboard.
- For doc pass 4 (wording in `r2-fix-live.md`): README near line 147 (the shortcut, text
  only, 63.5 KiB, Control+V on a Mac, the right-click menu on Windows and Linux), README
  line 233 ("고치는 중이다" goes once the user has typed), design.md lines 733, 757, 1413.
- Gate list: `scratchpad/verify/final.sh` now runs the viewer's Node tests and
  `dev/k8s-check.sh`; AGENTS.md's verification list needs the Node line too.
- Still running: QA owner `a99484d2d55e7850d` (measured runs). No gate, e2e, smoke or
  image build by anyone until it writes "QA measured runs done".

## 16:30 — QA measured runs done; image m3 with the new viewer; fix handoffs for M1 and the help call

- QA owner `a99484d2d55e7850d` done 16:22: 81 runs on `:m2`, records in
  `qa/results/2026-12-04-m2/` (git-ignored as a whole; shopping transcripts may hold the
  account name: never quote). Per set (success / runs, medians per run):
  - kr without shopping: budeul-browser 24/24 and 1 blocked (Gmarket, Cloudflare);
    agent-browser 22/25 (the 3 are check limits: answers right). Responses 4 vs 9, tool
    calls 3 vs 11, tokens 77,275 vs 305,401, wall 24.3 vs 26.2 s, cost of the set $0.114
    vs $0.325.
  - Naver Shopping on copies of the signed-in profile: 4/4, n=1 each, 7 page loads, no
    block, no buy/pay/order/cart click; copies removed; source volume untouched.
  - fixture 13/15 (sign-in-help 1/3: the model stopped and told the user, no
    `request_help`), global 9/12 (httpbin-form 0/3: the payment guard held "Submit
    order" as designed).
  - **Rule broken, to tell the user:** Yes24 got up to 28 page loads in 30 minutes
    (limit 20 an hour); the runner now counts agent-browser's loads properly.
  - New findings M1–M5 in `real-sites.md`. M2 (Gmarket challenges our Chromium, not
    agent-browser's Chrome, n=2 vs 1) is a lead only; nothing is to be changed in the
    browser to test it (owner's decision, see the automation-signal ruling).
- Image: `dev/image.sh` at 16:29, `localhost/budeul-browser:dev` = `:m3` (a1ba50b0ae03),
  with the Korean typing fix and paste. `budeul-browser-dev` runs on it at
  127.0.0.1:17310 (a new profile on the project's own dev volume, not the user's Naver
  volume). `/live/ime.js` and `/live/paste.js` are served. `dev/live.sh --no-open`
  works against it: page mode 600 in a 700 directory, token inside, right address; I
  removed the page and revoked the token (id 1).
- **Rulings:**
  1. httpbin-form: the task measures form filling, so it runs with the payment category
     allowed for that task; stopping at the approval stays covered by
     fixture-checkout-approval. QA owner changes the task and runs it again.
  2. M1: a bot check must be said in every `act` result whose final document is one,
     whatever `observe` is and whatever `until` waited for.
  3. Sign-in help: the model has to learn from the tool text and the page that
     `request_help` is the way a person reaches this browser, and that telling the user
     in its answer does not give them access. Two places: the `request_help` (and act)
     description, and one short note on a page whose visible form has secret fields.
- **Handoff to the closer `a156415d1e7cede0b` (Opus 5.5 xhigh), sent now:** M1 and the
  help-call texts, as ruled; owner of nb-driver, nb-api and nb-daemon for this job; e2e
  cases for both; no change to how the browser presents itself. Build dir of its own
  (`CARGO_TARGET_DIR=target/closer`), container names `budeul-browser-closer*`, ports
  173xx not in use; never the Naver volume. Notes appended to `r2-closer.md`.
- **Then:** QA owner reruns fixture-sign-in-help n=5, httpbin-form n=3 on the fixed image;
  I run the seccomp profile under podman once; the user tries Korean typing and Cmd+V on
  `budeul-browser-dev` with `dev/live.sh`; final gate (`scratchpad/verify/final.sh`),
  checkpoint, doc pass 4, final report.

## 16:32 — seccomp profile tried under podman; dev container ready for the user's typing test

- `scratchpad/seccomp/trial.sh profile`: image `:m3`, `--cap-drop=all`,
  `--security-opt seccomp=deploy/k8s/seccomp/budeul-browser-arm64.json` (podman machine,
  arm64). Result: ready; pid 1 `Seccomp: 2`, `CapEff: 0`; no `--no-sandbox`;
  `chrome://sandbox`: Layer 1 Namespace, PID namespaces Yes, Network namespaces Yes,
  Seccomp-BPF Yes, "You are adequately sandboxed."; `act goto https://example.com` ok.
  Container, volume and secrets of the trial removed. Not tried: the amd64 profile, a
  kubelet/containerd node (the profile is the same JSON, the runtime is not).
- `budeul-browser-dev` (image `:m3`, 127.0.0.1:17310, new profile) is on
  https://www.naver.com for the user's test of Korean typing and Cmd+V. The user opens the
  live view with `dev/live.sh` (opens their browser; a one-hour controller link).
- Running: closer `a156415d1e7cede0b` (M1, help-call texts), QA owner
  `a99484d2d55e7850d` (httpbin task setting; reruns wait for my word and the image tag).
- The ego-browser comparison (same eight `kr` tasks on the user's Mac) was offered to
  the user at 16:28 and is not answered: do not start it without their word.

## 16:33 — QA owner: httpbin task setting done, reruns wait for the image tag

- `qa/tasks/httpbin-form.json` now has `"daemon_policy": {"payment": "allow"}` (the
  existing field; the runner maps it to `BUDEUL_BROWSER_GUARD_PAYMENT=allow`); self-test
  98 of 98. Not run yet.
- **Ruling (to send with the image tag):** the three validated timeouts from a task file
  (`help_timeout_s`, `approval_ttl_s`, `control_idle_s`) and the runner's fixed
  loopback switch for fixture tasks stay; they are validated and documented. Nothing else
  from a task file may reach the container's environment.
- Waiting for: the closer's report (then image tag to the QA owner), the user's own test
  of Korean typing and Cmd+V on `budeul-browser-dev`, the user's answer on the
  ego-browser comparison.

## 17:09 — closer done (M1, help-call texts); rulings; image m4 being built

- Closer `a156415d1e7cede0b` reported (notes: new heading in `r2-closer.md`):
  - M1: every result on a bot check says so. `act` with no page shown gets one `[note]`
    line after the step, `[until]` and `[events]` lines (`ActData.bot_check` in JSON);
    `extract` gets it as its second line; `find` already had it. Wording in one place,
    `nb_api::tools::bot_check_note`. Cost with `observe: none`: +10 to +30 ms on typical
    fixture pages, about +400 ms on long-page; the next snapshot reuses the read.
  - Help call: new `REQUEST_HELP` text (473 characters), the password sentence of `ACT`,
    and a page note `[note] fields marked secret are for a person; if the task needs them
    filled, call request_help` (95 characters, once after `[view]`) when a secret field
    is in view, not disabled and outside banner/navigation/complementary/contentinfo.
  - Its numbers: `cargo test --workspace` 563 passed, e2e 155 + 4 + 6 = 165 of 165 on its
    own image; smoke not run. New e2e cases and fixture `fixtures/r2/header-sign-in.html`.
- **Rulings:**
  1. The secret note stays as built (it fired on dcinside.com's main page, whose sign-in
     box is inside `main`; not on naver.com, daum.net, ppomppu.co.kr). The words are a
     condition. No narrower rule now; instead the QA owner measures a false call: a
     fixture task on `secrets.html` that has nothing to do with signing in, passing only
     when the model does not call `request_help`, n=3.
  2. No cheaper bot-check test for `observe: none`; the cost is as measured above.
  3. QA task settings: the three validated timeouts and the fixed loopback switch stay.
- Image: `BUDEUL_BROWSER_IMAGE_TAG=m4 dev/image.sh` started in the background (log
  `scratchpad/verify/image-m4.log`). `:dev` = `:m3` and the container
  `budeul-browser-dev` stay as they are: the user is about to try the live view on it
  (asked at 17:09 how to run `dev/live.sh`).
- **Next:** when the image is there, send the QA owner the tag `m4` with rulings 1 and 3
  (reruns: fixture-sign-in-help n=5, httpbin-form n=3, the new unrelated task n=3,
  gmarket-search n=1 if an hour has passed). The final gate (`scratchpad/verify/final.sh`)
  after the user's typing test or once QA reruns are done, whichever comes first, since
  e2e and smoke load the machine.

- 17:11: image `localhost/budeul-browser:m4` (c89ec386160a) built; tag and rulings sent to the QA owner (reruns: sign-in-help n=5, new unrelated task on secrets.html n=3, httpbin-form n=3, gmarket n=1 if an hour has passed). `:dev` = `:m3` and `budeul-browser-dev` untouched.

## 17:19 — QA reruns on m4 done; M6 to the closer

- QA owner `a99484d2d55e7850d`, reruns on `:m4` (12 runs, $0.017): fixture-sign-in-help
  4/5 (m2: 1/3; the model called `request_help` in 4 of 5; the miss is a model mistake
  with the note in view), new fixture-sign-in-no-help 3/3 (no help call with the same
  note in view), httpbin-form 3/3 (payment allowed by the task; m2: 0/3), gmarket-search
  blocked again (3 of 3 today), and now the `act` itself ends with the bot-check note and
  the model stopped there. Self-test 103 of 103. M1 marked fixed on m4.
- New finding M6 (low): `act` has no `observe: "full"` though its description says "as in
  snapshot"; the model asked for it first in 3 of 3 runs of the new task and lost a call.
- **Ruling:** `act` accepts `observe: "full"`, the same as `snapshot` mode `full`
  (same cut and continuation rules). Low findings M3, M4, M5, R, K, G, F, L, Q, T4 stay
  as known limits for the final report; M2 stays a lead, nothing is changed in the browser.
- **Handoff to the closer `a156415d1e7cede0b`, sent now:** M6 only; unit tests and one
  e2e case; no full e2e run of its own (my gate runs everything right after).
- **Then:** `scratchpad/verify/final.sh` (all gates), tag, checkpoint `m4.tgz`, doc pass 4
  with README, final report. Still open with the user: their own try of Korean typing and
  Cmd+V on `budeul-browser-dev` (image `:m3`), and the ego-browser comparison.

## 17:23 — closer done with M6; my final gate started

- Closer `a156415d1e7cede0b`: `act` accepts `observe: "full"` (nb-api `tools/act.rs`, `schema.rs`; nb-driver `act.rs`; nb-cli `args.rs`); its numbers: `cargo test --workspace` 566 passed, new e2e case `long_page::an_act_that_observes_the_full_page_is_cut_and_continued_like_a_snapshot`. design.md line 232 (§4 table) still lists three values: for doc pass 4.
- My gate: `scratchpad/verify/final.sh` > `final.log`, image tag `final` (so `:dev` = `:m3` and the container `budeul-browser-dev` stay for the user), started 17:23 in the background.

## 17:24 — doc pass 4 sent to the doc writer (runs beside my final gate)

- **Handoff to the doc writer `a1b68b0766638d17d` (Opus 5.5 xhigh):** doc pass 4 on
  `docs/design.md`, `docs/process/implementation-plan.md`, `README.md` and `AGENTS.md`
  (verification list). Sources: this file from 15:19 on, `r2-fix-live.md` (15:09
  addition and the paste section), `r2-closer.md` (M1/help-call and M6 headings),
  `m4-harness.md`, `docs/process/notes/m3/qa-notes.md`, `real-sites.md` M1–M6, and
  `scratchpad/verify/final.log` once it has its "leftovers" step. Items: the seccomp
  ruling and the podman trial; Korean typing and paste in the viewer with what a person
  still has to try (the user's own test is open); measured QA on m2 and the reruns on m4
  with the agent-browser comparison and the Yes24 load-limit breach; the bot-check note in
  act and extract; the help-call texts and the secret note with its rule and the DCInside
  ruling; `observe: "full"` on act; M4 as built and what was run; final gate numbers;
  stage table, decision log, measurement tables. ego-browser: not measured, offered to the
  user, unanswered. Rules: plain Korean, ASCII only, no account names or anything from the
  shopping transcripts, no token values, code and qa/ and .dev-notes read-only, no commits.

## 17:31 — the user tried the live view on `budeul-browser-dev` (image `:m3`): "잘 된다"

- 17:28 the user ran `dev/live.sh` (live token 2, controller "owner"); the live view opened
  in their default browser on the Mac. I had asked them to try Korean typing with an input
  method, Enter, Cmd+V with Korean text, and Cmd+V in the middle of a syllable.
- The user's answer at 17:30, in their words: "잘 된다". My own evidence: the state shows
  the owner held the browser 08:29:11–08:30:21 UTC and handed it back; the tab is on
  `search.naver.com/...query=가나+초콜릿`, composed syllables and one search, where the
  earlier build left separate jamo in the address. For paste I have the user's word only;
  which browser they used and whether they tried Cmd+V in the middle of a syllable I do
  not know.
- So: Korean typing through an input method and paste are confirmed by the owner on a real
  Mac for the ordinary case. Still not tried by a person: Safari and Firefox by name,
  Windows and Linux browsers, Japanese and Chinese input methods, a phone.
- Told the doc writer (doc pass 4 running) to write it this way.
- The ego-browser comparison offered at 16:28 was passed over in three messages since: not
  asked again; listed as open in the final report.

## 17:42 — final gate: one e2e case failed in the full run; handoff to the harness

- `scratchpad/verify/final.log` (17:23–17:39, image tag `final`): fmt, taplo, clippy,
  deny, shellcheck, k8s-check rc 0; `cargo test --workspace` 566 passed, 0 failed (166
  ignored are the e2e cases); viewer Node tests 23 of 23; musl builds arm64 (daemon
  4,892,600 bytes, CLI 2,078,464) and amd64 (5,634,320 and 2,422,672); **e2e main 155 of
  156**, restart 4 of 4, settings 6 of 6; smoke all checks passed; no leftovers of the gate.
- The failed case: `live::a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can`,
  panic at `crates/nb-e2e/src/session.rs:363` (`y.parse()` in `Session::point`): the
  y after "입력란 위치: X," did not parse. My gate script kept only matching lines, so
  the panic text is lost. Alone it passed 1 of 1; the `live::` group passed 8 of 8 three
  times in a row.
- My reading, not proved: `fixtures/live.html` computes the point once while the script
  runs and again only on `resize`; on a tab that is not yet sized
  (`outerHeight` smaller than `innerHeight`) y comes out negative, "X,-N" leaves
  "X," as the digits, and `point()` reads the page once without waiting. In the full run
  it came while the machine was loaded (the user's live view on the other container at
  17:29–17:30, doc writer, builds).
- **Handoff to the harness `aa2d8a1e475d1aeab` (Opus 5.5 xhigh), sent now:** make the
  case sound: `Session::point` waits until the page shows a point on the screen (keeps
  the last text in its panic), the fixture recomputes when the window is sized and shown;
  try to reproduce first (loop, load) and say whether my reading holds; look for the same
  read-once pattern in other helpers. Then I run the whole gate again.
- Gate script: `final.sh` now keeps the e2e output in `e2e-final.log` and prints the
  lines after each panic.

## 17:46 — doc pass 4 written; one line waits for the gate rerun

- Doc writer `a1b68b0766638d17d`: `docs/design.md` 1,578 lines, `docs/process/implementation-plan.md`
  535, `README.md` 269, `AGENTS.md` 251. My spot checks: no Mermaid, no search words, the
  `observe` row has four values, README has paste (63.5 KiB), input methods, the seccomp
  trial and the owner's confirmation; AGENTS.md lists the Node test and `dev/k8s-check.sh`.
  `qa/README.md` already has the corrected sign-in wording (lines 128 and 173).
- The four files say the gate as `final.log` shows it (e2e main 155 of 156, the case
  named). To do after the rerun: send the doc writer the new numbers and the cause so that
  line is replaced; also `m4.tgz` → the checkpoint name I make then.
- It followed the code where my 17:19 entry was wrong: G, L, Q, T4 are fixed in the code
  (design §17), not known limits.
- Waiting for: harness `aa2d8a1e475d1aeab` (the flaky live-view case).

## 17:57 — harness fixed the flaky live-view case; whole gate started again

- Harness `aa2d8a1e475d1aeab` (notes appended to `m4-harness.md`): cause reproduced. On a
  new tab a page's script can run before Chromium has told the page where the window is:
  14 of 30 new tabs read `screenX screenY outerWidth outerHeight` as `0 0 0 0` at script
  time (inner size already 1280x713), right by `load`, and no `resize` follows. A page
  that computes a screen point once keeps a wrong one (`0,-455` on live.html), and the
  old `Session::point` read it once: my failure. Not a product fault for the tools (the
  window's place is there by `load`, before the daemon reports the navigation done).
- Fix: `fixtures/live.html`, `fixtures/help/sign-in.html`, `fixtures/fullscreen.html`
  recompute on resize, load, pageshow, visibilitychange and every 100 ms, writing only on
  change; `Session::page_when` (re-read every 200 ms, at most 10 s, panic keeps the last
  text) and `point()` on it; the same read-once pattern removed from four other cases
  (live, policy). Its proof: the case 20 of 20 on fresh containers; live 8, policy 2,
  help 4, control 10 once each; fmt, clippy clean.
- Side observation, for design §16 and the owner, nothing to be done by us: early scripts
  on about half of new tabs see an outer size of 0x0. A page that reads window geometry
  at script time gets it wrong; it is also something sites may read as a sign of an
  automated browser. Whether to change how tabs are opened is with the owner's decision
  on automation signals (I do not build or test hiding of them).
- Gate: `scratchpad/verify/final.sh` > `final2.log` started 17:57 in the background, image
  tag `final`; the e2e output is kept whole in `e2e-final.log`.

## 18:12 — second final gate: all green

- `scratchpad/verify/final2.log` (17:57–18:11, image tag `final`), every step rc 0:
  fmt, taplo, clippy `-D warnings`, `cargo deny check`, `shellcheck -x`,
  `dev/k8s-check.sh`; `cargo test --workspace` 567 passed, 0 failed (166 ignored are the
  e2e cases); viewer Node tests 23 of 23; musl builds arm64 (daemon 4,892,600 bytes, CLI
  2,078,464) and amd64 (5,634,320 and 2,422,672); **e2e main 156 of 156 (588 s), restart
  4 of 4, settings 6 of 6: 166 of 166**; `dev/smoke.sh` all checks passed. Nothing of the
  gate left behind. The whole e2e output is in `scratchpad/verify/e2e-final.log`.
- The first run (17:23–17:39) had e2e main 155 of 156; cause and fix in the entry above.
- To the doc writer now: replace the gate line in the four files with these numbers, add
  the cause of the first run's failure and the 0x0 observation (design §16), checkpoint
  name `final.tgz`.
- Then by me: checkpoint `.dev-notes/checkpoints/final.tgz`, tidy-up (stop
  `budeul-browser-dev`, `:dev` → the final image, remove this project's tags m2, m3,
  m4 and the two unused naver token secrets; the Naver profile volume stays), memory
  line, final report.

- 18:12: tidy-up done: `budeul-browser-dev` stopped and removed with its token secrets (`dev/run.sh --stop`); `:dev` = `:final` (ee540dd96667); tags m2, m3, m4 removed; the two unused naver token secrets and `scratchpad/live/naver-tokens.env` removed. Left: images `:final`/`:dev` and `probe-own-chromium:1`; volumes `budeul-browser-naver-profile` (the user's) and `budeul-browser-dev-data`; seven anonymous volumes from 09:24–11:08 (three hold `downloads journal profile [trace]`, this project's test data; four are empty), not removed: the user decides. Memory state line updated.

- 18:14: doc writer put the second gate run into `docs/design.md` (§14.3, §15 row 2, §16, §17) and `docs/process/implementation-plan.md`; checkpoint `.dev-notes/checkpoints/final.tgz` made (tree without target, .git, .dev-tokens.env, checkpoints and `qa/results`, which may hold the account name). Final report next.

## 20:11 — owner: "구조 정신없다", "AGENTS.md 다 지우고 필요한 것만"

- Doc writer finished the docs pass (architecture.md 289 lines, README 104, process/README 67,
  links checked). Root tool configs hidden by me: .clippy.toml, .rustfmt.toml, .taplo.toml,
  .cargo/deny.toml (fmt, taplo, cargo deny bans/licenses/sources still find them).
- Decided layout: root = AGENTS.md, README.md, Cargo.*, rust-toolchain.toml + folders;
  fixtures by topic (no r1/ r2/, nothing loose but index.html, style.css, README.md; real/
  stays as it is); qa/NOTES.md and the notes go to docs/process/notes in phase folders;
  qa/results/ ignored whole (numbers live in docs).
- To the doc writer (a1b68b0766638d17d): AGENTS.md from scratch, short and Korean; notes
  into phase folders; qa/NOTES.md moved; home paths in notes made relative; no fixture
  page names in AGENTS.md.
- To a fixture agent (new, Opus xhigh): regroup fixtures, update code, tests, testdata,
  qa/tasks, dev/, fixtures/README.md; no docs edits; mapping file for me. Then gate by me.
- 20:17: owner asked to fold the TOML files. Result: rustfmt.toml removed (defaults
  give no diff; the field-init shorthand is covered by clippy's redundant_field_names);
  clippy config at .cargo/clippy.toml, found through [env] CLIPPY_CONF_DIR in
  .cargo/config.toml (proved with a bogus key: clippy errors); deny at .cargo/deny.toml;
  .taplo.toml stays at the root (taplo finds config only there or by flag; with defaults it
  rewraps five Cargo.toml files at 80 columns). Fresh workspace lint, fmt, taplo, deny: green.

## 20:19 — owner: "sites/가 뭐지?", "dev/ → scripts/", "shell로 난잡한 로직 제거"

- sites/: no such folder; the owner most likely saw notes/real-sites/ (M3 real-site QA). To the
  doc writer: merge notes/real-sites/ and notes/qa/ into notes/m3/.
- Fixtures: proceeding with the topic layout (forms, secrets, frames, nav, dialogs, outline,
  guard, browser, live; real/ and icons/ unchanged). New agent "fixtures", Opus xhigh; no docs
  edits; mapping to scratchpad/fixture-moves.tsv.
- Scripts: new agent "scripts", Opus xhigh, audit first (read-only): per script and block,
  keep / simplify / move to Rust / drop, coverage lost. I decide, then it implements the
  rename dev/ → scripts/ and the cuts after the fixture agent is done with crates/nb-e2e.

## 20:21 — owner: "M3 같은 과정 단계가 왜 로직에 남아 있나"

- Owner is right: the tidy-up moved documents but left process words in code, tests,
  fixtures, scripts, qa and the final docs (grep of milestone, review, finding, note and
  decision-id words: design.md 320 lines, nb-guard tests 176, nb-driver src 64, nb-e2e 56,
  fixtures 36, nb-daemon src 21, qa 53, nb-api 16, nb-cli 20, architecture.md 10).
- Rule from now: process words (M0-M4, R1/R2, finding N, note names, decision ids, role
  names) live only in docs/process. Code and final docs say what and why, not when or which
  round.
- Also: toml layout back to the common pattern on the owner's question (clippy.toml and
  deny.toml at the root, [env] pointer removed; rustfmt.toml stays removed; .taplo.toml hidden).
- Handoffs (all Opus xhigh): A "fixtures" = fixture regroup + process words in fixtures/,
  crates/nb-e2e/, crates/nb-driver/testdata/, qa/lib, qa/tasks; B "crates" = process words in
  the other crates' src and tests; C "scripts" = audit of dev/ (read-only first);
  D = doc writer a1b68b0: process words out of README, AGENTS, architecture, design,
  qa/README, history moved to docs/process; AGENTS toml line and bot-check wording.
- 20:22: agent ids: A fixtures a5cfaaf9732e23751, B crates a58a05032f0e06481, C scripts audit a05c9347fc518728f, D docs a1b68b0766638d17d (resumed).
- 20:24: owner asked to keep rustfmt.toml; restored at the root from HEAD (4 lines).

## 20:30 — scripts audit (C) in; decisions

- C: 1,271 lines of dev/ shell → ~445 in scripts/. Decisions (mine):
  - smoke.sh goes, after a new e2e image.rs (uid 1000, no --no-sandbox, renderer seccomp and
    PID namespace from /proc, TCP listeners, daemon RSS, /v1/info product, environment.html,
    Korean and emoji fonts) and the small policy.rs / restart.rs / api.rs additions; the SIGKILL
    cookie case is in (signed-in profiles depend on it).
  - POST /v1/dev/cdp stays (record.py re-records driver testdata); fix record.py docstring
    (--allow-private no longer exists).
  - k8s-check.sh to ~70 lines: temporary overlay instead of sed; keep the silent security checks
    and the seccomp JSON rules; drop KEYS list, token, mount, probe, port and memory checks.
  - common.sh, image.sh, run.sh, e2e.sh, live.sh simplified as proposed; live.sh keeps the token
    rule, tested with a stub "open" on PATH (no browser opened on the owner's Mac).
  - New scripts/check.sh for the static checks; AGENTS.md lists check.sh, e2e.sh, build.sh --amd64.
  - QA: remove reanalyze and the needs/--include-needs gate ("needs": "M2" in 4 tasks).
  - Bash 3.2 compatibility stays (host /bin/bash 3.2.57).
- Order: C implements after A (owns crates/nb-e2e), B and D finish, since the dev/ → scripts/
  rename touches their files. Then the gate.
- 20:37: B (crates) done: process words out of 8 crates, no visible strings changed, table.rs labels reworded, fn r2 → beyond_the_words; lint clean, 567 tests pass, viewer 23/23; fmt left only nb-e2e trace.rs (A, in progress).
- 20:42: A (fixtures) done: 9 topic folders + real/ icons/; 65-row mapping in scratchpad/fixture-moves.tsv; process words 128 → 8 (SVG path data, C0 controls); host fixture server 109 files x 2 origins 200; fmt, lint, unit tests, qa selftest 103/103 ok; one pinned outline changed (index links, folder prefixes). A renamed needs "M2" → "daemon-settings" in 4 tasks; C to settle whether the gate stays.
- 20:42: to C: implement the scripts decisions now except README.md, AGENTS.md, docs/**, qa/README.md (D still on them); own e2e run with image tag tidy for its new cases; no Makefile until the owner answers.
- 20:45: D (docs) done: process words out of README, AGENTS, architecture, design (1,559 lines), qa/README; history to docs/process/notes/design-history.md (331); links 122/0 broken. To C: docs free.
- 21:01: C (scripts) done: 1,271 → 554 lines, smoke.sh gone, image.rs + restart/api/policy cases (e2e 172), needs gate and reanalyze removed, check.sh green, k8s-check 62/62, live.sh tested with a stub open. Gate scratchpad/verify/tidy.sh started (tag final), output tidy.log.
- 21:02: gate NOT started: the owner asked for a paste-ready prompt to hand the rest (full gate, design.md last-check line, commit rebuild, workspace commit) to another agent; two e2e runs would clash on the budeul-browser-e2e name, so this session holds.
- 21:05: owner: "여기서 진행". Gate tidy.sh started here (tag final) → verify/tidy.log.
- 21:05: commit plan ready: 568 files in 18 groups (scratchpad/commits/groups.txt), none unassigned; scans: emails only example domains, hex64 = Cargo.lock, sha256 files, noVNC tables, orders.csv digest; no home paths, no search words.

## 21:20 — gate on the tidy tree; someone else is working in this checkout

- Gate (verify/tidy.log, 21:05-21:19): check.sh rc 0 (fmt, taplo, clippy, tests, deny,
  shellcheck, k8s-check, viewer 23/23); amd64 build ok; e2e main 160/161, restart 5/5,
  settings 6/6. Failed: api::a_call_running_when_chromium_dies_ends_with_browser_restarted at
  the new tab-restore check (control.rs:75: only about:blank came back). It passed alone for C.
- Not this session's work, from 21:07 on: edits to crates/nb-api (tools/snapshot, find, act,
  schema), nb-cli (args, main, shape, mcp tests, cli tests), nb-driver (render, snapshot),
  README.md, docs/architecture.md, docs/design.md; new qa/lib/first_view_ab.py and qa/results
  runs (first-view A/B, perf-map, real Naver Map tasks); containers budeul-browser-until-*,
  -perf-acceptance, -qa-nb-view-ab-*, -perf-restart-fixed and images perf-map-*, perf-panels-qa.
  No reachable Claude session (ListAgents); a Codex app is running. Left all of it alone.
- The image under test was built before those edits (image created ~21:06, first edit 21:07:06),
  so the gate covers the tidy tree, not the tree as it is now.
- Held: commit rebuild and :dev retag. Rewriting HEAD and the index under another agent, or
  committing its half-done edits, is not mine to do. Asked the owner.
- 21:31: owner: the performance work in this checkout is theirs; wait. Next when they say it is done: fix the tab-restore e2e check, gate on the combined tree, :dev retag, commit rebuild, workspace commit.
- 21:32: owner stopped the performance work; finishing here.
- 21:35: owner: "바로 작업해". Snapshot of the combined tree (573 files) in scratchpad/commits/before.txt; scans clean (vendor authors, an image id). Gate run 2 (tidy.sh → tidy.log) started; the other work's e2e runs (perf-release-test, perf-verify-all) still running beside it. Commit rebuild in parallel.
- 21:36: new history on tidy-main, commits 01-15 (8d73c51 … e9d9ed3); old main kept as backup/pre-tidy (3d03209). cargo check --workspace --all-targets --offline on each of the 9 crate commits, own tree only: all rc 0. Waiting for gate run 2 before 16-18.
- 21:49: gate run 2 on the combined tree (21:35-21:49): check.sh rc 0 (cargo test 570 passed, 0 failed, 176 ignored = e2e; deny ok; k8s ok; viewer 23/23); amd64 build ok; e2e main 165, restart 5, settings 6 = 176, all passed; no containers left. :dev → :final f18c0be2d3b4; old ee540dd96667 removed (ours, untagged). To the doc writer: README 172 → 176, design §14.3 counts and the last-check line.
- 21:50: doc writer: README 176, design §14.3 counts (main 165, 176 in all) and the last-check bullet (21:35-21:49 run); workspace AGENTS.md row now starts at docs/architecture.md; links 149/0 broken. Next: commits 16-18, tree check against the snapshot, tidy-main → main, workspace commit on a branch.
