# R1 response: daemon fixer

Items from `docs/process/notes/review-1/r1-decisions.md` ("Daemon fixer"): D1(d), D2, D6, D7, D8, D9, D11, the
rest of D12, R5 (supervisor part). Container `nodeul-browser-dev2` on 127.0.0.1:17313, volume
`nodeul-browser-dev2-data`, scripts in
`/private/tmp/claude-501/s/554881358648/scratchpad/dev2/` (`run2.sh` creates the container from
the shared image and copies a daemon binary in before starting it, so the shared image is not
rebuilt for each try).

## Reproduced before fixing (image 43e1589c8733, daemon as built at 05:00)

- D2: `x11probe.py` as 65534: `setup status: success`, `XTEST present: True`.
- D6: with tokens as variables (`--secret ...,type=env`), `/proc/<pid>/environ` (names only,
  read as uid 1000) of Xvnc, openbox, Chromium and both crashpad handlers held
  `NODEUL_BROWSER_AGENT_TOKEN` and `NODEUL_BROWSER_CONTROL_TOKEN`.
- D7: `slow.py` (200 TCP connections with half a request head, 45 s idle): 200 of 200 still
  served.
- D8: one `act wait 9000` running and three queued, `podman stop --time 90`: 45,239 ms (the
  three queued each waited 15 s for a browser). A TCP client with half a head plus an
  agent-socket client with the head and half a body, `podman stop --time 25`: 25,162 ms
  (SIGKILL; no "stopped" line).
- D9: `adopt.py` (client 1 sends `act wait 3000`, client 2 the same call 0.5 s later, client 1
  hangs up at 1 s): client 2 got `cancelled` 0.51 s after it sent.
- D12/D14: on `agent.sock`, `POST /v1/tools/request_help` 404 empty body; `GET
  /v1/tools/act` 405 empty; a 3 MB body 413 `text/plain` "Failed to buffer the request body".

## Items

- D2 fixed: `display.rs` writes a new 16-byte MIT-MAGIC-COOKIE-1 to `<run dir>/xauthority` (0600, created new each start), starts Xvnc with `-auth` and `-nolisten local` (no abstract socket), and gives `DISPLAY`/`XAUTHORITY` only to openbox and Chromium (`display::Client::grant`). Tests: `the_cookie_entry_matches_any_display_in_the_xauthority_format`, `the_cookie_file_is_new_each_time_and_only_its_owner_may_read_it`. Container: reviewer's `x11probe.py` as 65534 now `setup status: failed` (was success + XTEST); uid 1000 without the cookie failed, with it success; 65534 cannot read the cookie; VNC `vnc.sock` greets uid 1000 with `RFB 003.008`, 65534 gets EACCES; Chromium and openbox run.
- D6 fixed: new `child.rs`, `child::command()` clears the environment and passes only `PATH HOME LANG LANGUAGE LC_ALL TMPDIR` (if set); Xvnc, openbox and Chromium are started through it, and the callers add `DISPLAY`, `XAUTHORITY`, `TZ`. Test `a_child_sees_only_the_passed_variables_and_what_the_caller_sets` (fails without `env_clear`). Container, tokens as variables (`type=env` secrets), names from `/proc/<pid>/environ` read as uid 1000: Xvnc `HOME LANG PATH`; openbox `DISPLAY HOME LANG PATH XAUTHORITY`; Chromium `DISPLAY HOME LANG PATH TZ XAUTHORITY`; crashpad handlers the same plus `DBUS_SESSION_BUS_ADDRESS` (Chromium sets it); no `NODEUL_BROWSER_*` in any child (the daemon and tini still hold them, as they must).
- R5 (supervisor part) fixed: `browser.rs` `run_once` also ends when the DevTools connection ends while Chromium lives (`connection_ended`, the end of a subscription to a session id that is never used), kills it, and the usual restart with backoff follows (`Restarting`, `/readyz` 503, `restarts` + 1). Test `a_browser_whose_devtools_connection_ends_is_killed_and_started_again` (fake pipe closed; fails with `connection_ended` made `pending`). Container (this build's nb-cdp, whose reader still ends the connection on an oversized message): dev CDP `Runtime.evaluate` of `'a'.repeat(140*1024*1024)` -> `nb_cdp: stopped reading the DevTools pipe error=a message is larger than 134217728 bytes`, 17 ms later `the DevTools connection ended while the browser ran; killed it`, `/readyz` 503 from t=2.9 s to 3.6 s, new pid 133, `restarts: 1`, old pid gone; the caller got 502 `{"ok":false,"error":{"code":"internal","message":"the DevTools pipe is closed"}}`.
- D8 fixed: on SIGTERM `Calls::close()` cancels every running and queued call at once and refuses new ones (`the browser service is stopping`, not journaled); the browser gets `CLOSE_GRACE` 7 s, openbox and Xvnc 1 s together, then `Servers::stop(DRAIN_GRACE = 1 s)` answers what is open and closes the rest (stop budget about 9 s, written in `main.rs`). Tests: `closing_cancels_every_call_and_every_later_one_and_journals_no_new_act` (calls.rs), `closing_ends_the_running_and_the_queued_calls_at_once` (routes.rs, 4 acts and a snapshot cancelled at elapsed zero), `the_stop_answers_what_runs_and_then_closes_what_never_finishes` (serve.rs). Container: one `act wait 9000` running + three queued, `podman stop --time 90`: 184 ms (was 45,239 ms), all four `cancelled`, log `shutting down cancelled=4`, `stopped ms=54`; a TCP client with half a head + an agent-socket client with half a body, `podman stop --time 25`: 1,196 ms (was 25,162 ms with SIGKILL), log `stopped ms=1044`.
- D7 fixed: new `http/serve.rs` serves each listener with hyper directly: header read timeout 10 s (also the idle timeout of a kept-alive connection), body read timeout 10 s, body cap 1 MiB, head cap 16 KiB, 64 connections per listener, TCP keepalive 30 s/10 s x3; at the cap a new connection closes the oldest one that is not inside a request, and waits only when all 64 are inside one (so stalled clients cannot keep the health probe or the agent out). Constants in `serve::LIMITS`. Tests: `a_head_that_never_ends_and_an_idle_connection_are_closed_in_time`, `at_the_cap_a_new_connection_closes_the_oldest_one_outside_a_request` (fails without the abort), `at_the_cap_a_new_connection_waits_while_every_one_is_in_a_request`, `a_body_that_is_slow_or_too_large_is_refused_with_an_error_body`, `a_client_that_hangs_up_drops_its_handler`. Container, `slow2.py` (200 TCP connections with half a head): a fresh `/healthz` right after them answered in 0.04 s, 137 closed at once by the cap, the other 63 at 10 s, 0 of 200 served after 45 s (was 200 of 200). With a plain cap (first try) the fresh `/healthz` waited 15 s and failed, hence the eviction.
- D9 fixed on the daemon side, needs one change in `http/tools.rs` (below): `calls::Outcome` counts the requests that wait on an `act` and cancels it only when the last one goes. Test `a_call_is_cancelled_only_when_the_last_request_that_waits_for_it_goes`. Container with a scratch build that has the `tools.rs` change below applied (not in the tree): `adopt.py` second client got the real result `[act] 1 of 1 steps ok · 3,001 ms` after 2.50 s (was `cancelled` after 0.51 s); a single client that hangs up still cancels the call (`hangup1.py`: replay says `cancelled` at 1,000 ms).
- D11 fixed: `routes.rs` serves `POST /v1/tools/request_help` with 404 `{ok:false,error:{code:"invalid_argument", message:"request_help is not available in this build of the browser service: no person can be reached through it yet. Do not call it again; tell the user what a person has to do"}}`. Test `request_help_says_that_nobody_can_be_reached_yet`. Container: 404 with that body; `nodeul-browser request-help` exits 3 and prints it, but then appends invalid_argument's next step "fix what the message names and call again", which contradicts "do not call it again" (see the driver fixer list).
- D12, HTTP errors (finding 14) fixed: a router fallback (404 `there is no call {method} {path}`), a method-not-allowed fallback (405), the body limits (413, 400, 408), 401/403 of `access.rs` and the dev CDP errors all answer `{ok:false,error}` through `routes::refusal`; 401 keeps `WWW-Authenticate: Bearer`. Tests `what_is_not_served_is_an_error_body_with_its_status`, `a_body_that_is_slow_or_too_large_is_refused_with_an_error_body`, access tests. Container: 404, 405, 413 (3 MB body) and the control socket's 404 all JSON.
- D12, run directory (finding 13) fixed: new `dirs.rs`; at start the daemon creates the run directory or checks it: must be a directory of the daemon's uid (else it refuses to start and says whose it is), made exactly 0755. Tests in `dirs.rs` (creates, tightens 0755 and 1777, refuses a file and `/`). Container: `/run/nodeul-browser` 0755 browser.
- D12, cancel of a finished call (finding 12) not fixed: it needs the driver to say when a cancel can no longer change the outcome; the API is in nb-driver (driver fixer, below). The `calls.rs` side is one line once it exists.
- D1(d) fixed: `profile/`, `downloads/` and `journal/` are created or made 0700 and must belong to the daemon's uid (`dirs::own`); the daemon sets umask 077 first thing in `main`, so every file it and its children create is 0600 (journal hour files, `counters.json`, profile, downloads, cookie), sockets still get 0666/0600 after binding; journal files an earlier daemon left looser are made 0600 at start (`dirs::tighten_files`). Tests `files_made_after_the_umask_are_private_and_old_journal_files_are_tightened` (fails without the umask), the `own` tests. Container, old volume: `498980.jsonl`, `498981.jsonl`, `counters.json` were 0644, now 0600; fresh volume after an `act` and a snapshot: of 138 files and every directory under `/data`, only `/data` itself (the volume root, podman's) allows group or others.

## For the driver fixer

1. D9, `crates/nb-daemon/src/http/tools.rs`, `act`, arm `Begin::Run`: drop the guard, since
   `calls::Outcome` now cancels the call when the last request waiting on it goes:

   ```rust
   Begin::Run(ticket, outcome) => {
       tokio::spawn(run_act(app, request.arguments, ticket));
       answer(calls::outcome(outcome).await)
   }
   ```

   With the guard left in, the first client's hang-up still cancels the call that a second
   request waits on (D9 stays open). Keep `CancelOnDrop` for the read tools (each of those
   requests is its own call). Test for `http/tests.rs`, next to
   `a_client_that_hangs_up_cancels_its_call_and_the_journal_has_the_end`: client 1 sends
   `act wait 300` and is aborted at 100 ms while client 2, sent at 50 ms with the same
   `call_id` and arguments, waits; client 2 gets `ok: true`, and the journal has the end. I
   ran all 51 daemon tests with this change applied in a scratch copy: they pass.
2. D12, finding 12 (cancel reported after every step ran): in nb-driver `Cancel`, a flag the
   driver sets once a cancel can no longer change the outcome (after the last step and
   `until`, before the final observation), and `pub fn cancel_steps(&self) -> bool` that
   cancels and says whether steps or waits were still to stop. Then in `calls.rs`,
   `Calls::cancel` keeps an id only when `act.cancel.cancel_steps()` is true (one line in
   `cancel`; I can make it, or you can, whoever is in the tree after the API lands).
3. D11: `request_help`'s 404 uses `invalid_argument`, whose next step ("fix what the message
   names and call again") contradicts the message ("do not call it again"); the CLI prints
   both. A dedicated code in nb-api, for example `not_available` with the next step "This
   call is not available in this build; do not call it again, and tell the user what a person
   has to do.", and then `routes.rs::request_help` uses it (one word to change).
4. Do not add a `request_help` route in `tools.rs`: `routes.rs` has it, and axum panics on
   two handlers for one path.
5. `http/tests.rs::an_act_that_began_before_the_daemon_was_killed_is_refused_not_run` fails
   in the tree since your D5 sentence change in `error.rs`; the test is yours.
6. D1(d) files: nothing to do in `journal.rs`/`marks.rs`; the daemon's umask 077 makes the hour
   files and `counters.json` 0600, and old ones are tightened at start. An explicit
   `.mode(0o600)` there would not hurt.
7. Optional: `Cdp::closed()` (a future that ends with the connection) would replace the
   subscription to an unused session id that `browser.rs` uses as that signal today. And a
   cancel reason "the browser service is stopping" would let a call cancelled by SIGTERM say
   so instead of the plain `cancelled`.
8. Once your reader no longer ends the connection on an oversized message, the container
   check for R5 above no longer reproduces that way; the supervisor's unit test still covers
   any end of the pipe.

## For the harness side

1. e2e `users::nobody_reaches_the_tools_but_not_control_or_the_tokens`, add as 65534: an X11
   connection setup on `/tmp/.X11-unix/X0` without a cookie fails (the reviewer's
   `x11probe.py` prints `setup status: failed`), the abstract socket `@/tmp/.X11-unix/X0` is
   refused, `/run/nodeul-browser/xauthority` cannot be read, `vnc.sock` gives EACCES.
2. Environment of the children: for every pid whose command is Xvnc, openbox, chromium or
   chrome_crashpad_handler, the names in `/proc/<pid>/environ` (read as uid 1000, names
   only) include no `NODEUL_BROWSER_`; meaningful with the tokens given as `type=env`
   secrets, as `dev2/run2.sh --env-tokens` does.
3. Modes on a fresh volume after one act: `/data/profile`, `/data/downloads`,
   `/data/journal` 700; `find /data -mindepth 1 -perm /077 ! -type l` prints nothing;
   `/run/nodeul-browser` 755, `xauthority` 600, `agent.sock` 666, `control.sock` and
   `vnc.sock` 600.
4. Error bodies on `agent.sock`: `POST /v1/tools/request_help` 404, `GET /v1/tools/act`
   405, `POST /v1/nowhere` 404, a 2 MB body to `act` 413; each a JSON `ErrorResponse`
   with `ok: false`.
5. Slow clients: 200 TCP connections with half a head, then a fresh `GET /healthz` answers
   in under 1 s; after 12 s none of the 200 is served.
6. Shutdown: `podman stop --time 30` with one `act wait 9000` running and three queued
   ends in under 10 s (184 ms here) and every call says `cancelled`; the same with a
   half-head TCP client and a half-body socket client (1.2 s here); the log has `stopped`.
7. Deployment (§10, devops): the daemon refuses a run directory that is not its own, so a
   Kubernetes `emptyDir` must not be mounted at `/run/nodeul-browser` itself (root-owned);
   mount it at `/run` and let the daemon create the directory. Prefer an exec probe
   (`nodeul-browser health` on `agent.sock`) to a TCP probe: up to 64 TCP clients each
   inside a request can still make a TCP probe wait (NetworkPolicy is the control there).
8. Design doc (§8, §9), whoever owns `docs/design.md`: the stop is now SIGTERM -> every call
   cancelled -> browser close up to 7 s -> display 1 s -> listeners 1 s, about 9 s at most;
   the HTTP limits are those of `serve::LIMITS` above.

## Checks run (2026-12-04)

- `cargo fmt -p nb-daemon` (no change to `journal.rs`, `marks.rs`, `http/tools.rs`,
  `http/tests.rs`: checksums before and after), `taplo fmt`, `cargo deny check` (advisories,
  bans, licenses, sources ok). New direct dependencies of nb-daemon: `socket2` (already in
  the graph through tokio; root `Cargo.toml` names it with feature `all`), `hyper`,
  `hyper-util`, `http-body-util` (workspace), and nix features `fs`, `user`.
- `cargo clippy -p nb-daemon --all-targets --all-features -- -D warnings`: fails in the
  tree on `nb-cdp/src/connection.rs:405` (`single_match`, driver fixer's file, mid-edit);
  with `--no-deps` the daemon crate is clean, and the full command is clean in the scratch
  copy (checkpoint `m1-before-review` + my files).
- `cargo test -p nb-daemon`: 51 of 52 pass in the tree; the one failure is
  `http::tests::an_act_that_began_before_the_daemon_was_killed_is_refused_not_run` (D5
  sentence, see the driver fixer list). 52 of 52 in the scratch copy.
- `dev/build.sh`, then `dev/smoke.sh` (rebuilt `localhost/nodeul-browser:dev` from the tree):
  all checks passed; daemon RSS 2.7 MB, stops 178-196 ms, cookies survive stop and kill,
  restart after Chromium is killed 782 ms.
- On the rebuilt image (tree daemon, not the scratch one): no `NODEUL_BROWSER_*` in any
  child, `x11probe.py` as 65534 failed, error bodies JSON, stop with four calls 188 ms
  (`cancelled=4`, `stopped ms=48`), stop with half-open clients 1,202 ms.
- Removed: container `nodeul-browser-dev2`, volume `nodeul-browser-dev2-data`, its two
  secrets, the scratch token file. The previous image `43e1589c8733` stays untagged because
  `nodeul-browser-dev` (driver fixer) still uses it.

## Not verified

- D9 in the tree: it needs the `tools.rs` change above; verified only with that change in a
  scratch build.
- R5 with the driver fixer's new reader: an oversized message no longer ends the connection,
  so nothing on the container ends the pipe without killing Chromium; the unit test closes
  the fake pipe.
- The worst-case stop (a browser that takes the full 7 s to close plus stalled clients) was
  not reproduced; about 9 s by the constants.
- amd64 image, Kubernetes (`emptyDir` run directory, probes): not run.
