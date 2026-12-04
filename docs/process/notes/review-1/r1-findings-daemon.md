# R1 findings: daemon (`crates/nb-daemon/`, `crates/nb-api/`)

Reviewer: independent review (round 1), 2026-12-04. Scope: `crates/nb-daemon/` (config, http,
calls, journal, marks, browser, display, main) and `crates/nb-api/` (types, schemas,
descriptions, error codes). Contract: docs/design.md §4, §5, §8, §9, §12;
`docs/process/notes/design/decisions-after-m0.md` (wins where it differs); AGENTS.md. Parts of `nb-driver`
were read only where the daemon's paths go through them (`lib.rs` `enter`, `wait.rs`, the
start of `act.rs`). `docs/process/notes/m1/m1-driver.md` was read after the first pass; where a finding
goes against a decision stated there, it says so.

No source file was edited. Unit tests ran in `target/review`: nb-api 34 and nb-daemon 33
pass. One
container, `nodeul-browser-review-daemon` (image `localhost/nodeul-browser:dev` 43e1589c8733,
tokens from a generated `--env-file`, `NODEUL_BROWSER_ALLOW_LOOPBACK=1`, 127.0.0.1:17330), was
used for the checks marked "run", then removed with its anonymous volume; the token files
were deleted. Host port 9222 and the e2e and smoke containers were not touched. Probe
scripts: `/private/tmp/claude-501/s/554881358648/scratchpad/review-daemon/`.

Counts: bug 4, risk 9, waste 0, cleanup 2.

Severity words as in the harness review: **bug** = wrong against the contract or cannot do
its job; **risk** = can cause harm or a silent regression; **waste** = time or resources spent
for nothing; **cleanup** = small inconsistency.

---

## 1. Text the agent sends with `fill`, `type` and `dialog` is journaled, refused secrets included

- Where: `crates/nb-api/src/tools/act.rs:333` (`StepOutcome.step: Step`, serialized with its
  `text`); `crates/nb-driver/src/act.rs:274` (`step: step.clone()` for every step, run or not);
  `crates/nb-daemon/src/http/tools.rs:113-114` (the body goes to the journal);
  `crates/nb-daemon/src/journal.rs:261-265` and `src/main.rs:91-103` (files and directories
  with the default umask: `0644` in `0755`).
- Severity: bug (a secret reaches the disk).
- Scenario: a page has `<input type=password>`. The agent sends
  `fill e1 "MyRealPassw0rd!"` (the user told it the password). The driver refuses the step with
  `secret_field`, as it should, but `data.steps[0].step` still holds
  `{"do":"fill","ref":"e1","text":"MyRealPassw0rd!"}`, and the response is written to
  `/data/journal/<hour>.jsonl` and kept 24 to 25 hours. The same happens to a secret in a step
  listed as not run (step 3 of a batch that stopped at step 2) and to a `dialog` prompt answer.
  Run: `grep -c MyRealPassw0rd /data/journal/*.jsonl` gave 1 after that call, and
  `/data/journal` and its files were readable as uid 65534, which AGENTS.md treats as the
  agent's stand-in.
- Against the stated decision: m1-driver.md "For M2" says typed text is on the volume "not
  secrets typed by `fill`/`type` into secret fields: those steps are refused", and the
  coordinator accepted "keep, document `/data/journal` as sensitive like the profile" on that
  premise. The premise is false (refusal does not remove the text from `data`), and the
  journal is not kept like the profile: Chromium makes `profile/Default` 0700, the journal is
  world-readable.
- Smallest fix: give `StepOutcome` its own form of the step that drops `text` (for example the
  char count, as the text form `type N chars` already does) at least for steps that failed or
  did not run, or for all `fill`/`type`/`dialog` steps. Leave `Step`'s own `Serialize` alone:
  the `call_conflict` fingerprint (`http/tools.rs:71-72`) serializes the arguments with it and
  must keep telling two texts apart. Create `/data/journal` 0700 and its files 0600
  (`DirBuilder::mode`, `OpenOptions::mode`; also `counters.json.new`). Test: a refused secret
  fill whose text appears in neither `data` nor the journal file.
- Verified: run (both the unknown-ref and the secret-field case).

## 2. A queued `act` spends its own time limit waiting for the one before it

- Where: `crates/nb-driver/src/act.rs:161-162` (`started` is taken before `enter`, which waits
  for the turn and up to 15 s for a browser) and `:193` (`batch_deadline: started + batch_timeout`).
- Severity: bug.
- Scenario: act A is three `wait 9900` steps (29.7 s). Act B, `wait 3000`, is sent 0.5 s later
  and waits for the turn. When B gets it, 0.3 s of its 30 s are left: B fails with
  `timeout: the call reached its limit of 30 s during this wait` and `elapsed_ms` 30,002,
  although its one step needed 3 s. A step other than `wait` fails with "reached its limit
  ... before this step" without being tried. Models that send tool calls in parallel (Claude
  Code does) and any call made while the browser restarts (up to 15 s in `enter`) hit this.
- Smallest fix: start the batch clock when the turn is granted and the browser is there (take
  `started` after `enter` and `ready_tab`), and report the time spent waiting separately if it
  is wanted. Test: two acts sent together each get their own full batch limit.
- Verified: run (A and B as above through the CLI as nobody).

## 3. An `act` that ran can come back as `internal`, "retry once"

- Where: `crates/nb-daemon/src/http/tools.rs:187-196` (`cover` failing replaces the whole
  response with `failed(...)`), `:222-226` (`answer(None)` for a task that ended without a
  result), with `crates/nb-api/src/error.rs:81-82` (`internal`: "retry once").
- Severity: bug (by reading; the trigger is narrow, the consequence is the one the journal
  exists to prevent).
- Scenario: `/data` fills up during an act (Chromium's disk cache and `/data/downloads` share
  the volume), or the disk returns EIO. The steps have run (a "결제하기" click included). The
  ref counter needs its next block, `Marks::write` fails, and the response becomes `internal:
  act failed inside the daemon: the result is withheld because the ref counter cannot be
  saved ... retry once`. That body is journaled, so the same `call_id` gets it again; the
  model, told to retry, sends the steps again under a new `call_id` (the CLI and StoneTread
  make one) and pays twice. A panic in the call's task (`answer(None)`) gives the same advice
  after an unknown number of steps.
- Smallest fix: for `act`, never answer "retry" once the call may have acted. When `cover`
  fails, keep `ok`, `error` and the step lines (`ActData::report`) and drop only the
  observation, which is where new refs are, with a `[note]` that the page must be read again;
  for `answer(None)`, use the message and next step of the "began, outcome unknown" case
  (finding 4).
- Verified: by reading the path end to end; not run (needs a full volume).

## 4. Next-step sentences that say something else than §4.9

- Where: `crates/nb-api/src/error.rs:53-56`, `:75-78`; `crates/nb-daemon/src/http/tools.rs:92-98`;
  `crates/nb-driver/src/wait.rs:88`.
- Severity: bug for `cancelled` and for the unfinished `act`; cleanup for the rest.
- Scenario, code by code:
  - `cancelled`: §4.9 says the caller does not do it again unless told to. The sentence says
    "take a snapshot to see where it stopped before doing anything else", which reads as
    "then carry on". A person who cancels a payment batch through `/v1/cancel` wants the
    agent to stop. The text also says it twice: `cancelled: the call was cancelled. The call
    was cancelled; take a snapshot ...` (run).
  - `browser_restarted` for an `act` that began before a restart (`Begin::Unfinished`): the
    message says how far it got is unknown, then the sentence says "every tab and ref is
    gone; take a new snapshot and open the page again if needed". Tabs are not gone: the
    session is restored (§9.3, `RestoreOnStartup`). "Open the page again" invites redoing an
    act that may have paid. The same sentence is used when the daemon only shut down
    (finding 8) and when a call's journal result could not be written (no restart at all).
  - `timeout`: §4.9 says decide from the observation. An `act` result already carries it, yet
    the sentence asks for a snapshot: one more model turn per timeout, the cost §12 ranks first.
  - `not_editable`: the sentence is written for `fill`/`type` ("does not take text; fill an
    input ..."), but decision 4 also sends `select` on a non-native list and `check` on a
    non-checkbox here, whose messages say "click it". The line then gives two opposite
    instructions.
- Smallest fix: `cancelled` "Do not run the steps again unless you are asked to; read the page
  in this result first."; `browser_restarted` "Take a new snapshot; refs are gone, tabs may
  have been reopened. If an act was cut off, check the page before repeating any of its
  steps."; `timeout` "Look at the page in this result (or take a snapshot if there is none),
  then decide the next step."; `not_editable` worded for both cases ("follow the message:
  fill a text field, or click the option"). Pin the unfinished-act wording in
  `http/tests.rs` as is done now.
- Verified: texts run (cancelled, unfinished act) or read (others).

## 5. The X display is open to every user in the container, with XTEST

- Where: `crates/nb-daemon/src/display.rs:52-68` (Xvnc without `-auth`), `:82-88`.
- Severity: risk.
- Scenario: Xvnc listens on `/tmp/.X11-unix/X0` (mode 0777) and on the abstract socket
  `@/tmp/.X11-unix/X0`, without an authorization file. As uid 65534 a raw X11 connection setup
  returned "success" and `QueryExtension XTEST` returned present (run,
  `review-daemon/x11probe.py`). Anything running as nobody (the MCP server, the fixture, any
  `podman exec --user 65534`) can therefore read the screen and send keys and clicks to
  Chromium: it can type into password fields (around `secret_field`), and in M2 click a
  guarded button around the approval token and act while a person holds control. AGENTS.md
  and §8.3/§8.4 rest on "agent.sock is open to it; control.sock is not"; the display is a third
  door that `vnc.sock`'s 0600 does not close. Chromium's renderers cannot reach it (own network
  namespace, no file access), so this is about local users, not pages.
- Smallest fix: the daemon writes an MIT-MAGIC-COOKIE to a 0600 file in its run directory,
  starts Xvnc with `-auth <file>` (and `-nolisten local` to drop the abstract socket), and
  passes `XAUTHORITY` to openbox and Chromium. Add the X socket to the e2e case
  `users::nobody_reaches_the_tools_but_not_control_or_the_tokens`.
- Verified: run.

## 6. Tokens given as variables reach Chromium, crashpad, Xvnc and openbox

- Where: `crates/nb-daemon/src/browser.rs:184-196`, `crates/nb-daemon/src/display.rs:52-88`
  (children inherit the daemon's whole environment).
- Severity: risk.
- Scenario: §8.4 allows tokens from variables, the usual way a Kubernetes Secret arrives. With
  `NODEUL_BROWSER_AGENT_TOKEN` and `NODEUL_BROWSER_CONTROL_TOKEN` set, `/proc/<pid>/environ`
  of the Chromium browser process, both `chrome_crashpad_handler` processes, Xvnc and openbox
  held both (run, names only were printed). The zygotes' environ area reads blank because
  Chromium overwrites it for its process title, so whether renderers keep a copy in memory was
  not established. The control token then sits in every process that parses web content's
  IPC or the X protocol, and in every crash dump crashpad writes. Harness finding 8 covered
  `podman exec` children; this is the daemon's own children.
- Smallest fix: `env_remove` the four token variables (both names and both `_FILE` names) on
  each `Command`, or `env_clear()` and pass `HOME`, `PATH`, `LANG`, `TZ`, `DISPLAY`
  explicitly.
- Verified: run.

## 7. The TCP listener has no header timeout and no connection cap

- Where: `crates/nb-daemon/src/http/mod.rs:65-79` (`axum::serve` builds hyper without a timer,
  so hyper's 30 s `header_read_timeout` default is not in force).
- Severity: risk.
- Scenario: 200 connections to 7310 that sent half a request head without a token were all
  still served after 45 s idle (run, `review-daemon/slow.py`); the fd limit is 524,288. Anyone
  who can reach the port (the pod network; also K3s's NetworkPolicy fail-open window at pod
  start, §10) holds a task and buffers per connection on the daemon's one thread, and each
  such connection also stops the daemon from exiting (finding 8). A half-open client (no FIN)
  is never noticed either: no TCP keepalive is set.
- Smallest fix: serve with `hyper_util`'s builder plus `.timer(TokioTimer)` and a
  `header_read_timeout` of a few seconds, cap concurrent connections per listener (a
  semaphore in a small `axum::serve::Listener` wrapper), and set TCP keepalive on accepted
  sockets.
- Verified: run.

## 8. Shutdown has no time limit: queued calls and stuck clients hold the exit

- Where: `crates/nb-daemon/src/main.rs:155-166` (waits for every connection with no bound);
  `crates/nb-daemon/src/browser.rs:83-87` (`detach` on shutdown) with
  `crates/nb-driver/src/lib.rs:266-292` (`enter` holds the turn while it waits 15 s for a
  browser).
- Severity: risk.
- Scenario: (a) SIGTERM while one act runs and three wait for the turn: the running one ends
  with `browser_restarted` at `Browser.close`, then each queued one takes the turn and waits
  15 s for a browser that will not come, one after the other. `podman stop --time 90` took
  46 s; Kubernetes' 30 s grace (§10) would SIGKILL it. Each queued caller is told "the browser
  is not running and did not start within 15 s. The browser restarted ...", which is not what
  happened. (b) One client on `agent.sock` that sent headers and half a body, or one
  unauthenticated TCP client with half a header, keeps the daemon from exiting until SIGKILL
  (`podman stop --time 25` took 25 s, `--time 20` took 21 s; the "stopped" log line never came).
  The browser is already closed by then, so nothing is lost but time, and the pod's next start
  waits for the kill.
- Smallest fix: tell the driver that the daemon is stopping (a flag `enter` checks before it
  waits for a browser, answering at once), and bound the listener drain in `run`
  (`tokio::time::timeout` of a few seconds around the `join_next` loop, then
  `servers.abort_all()`).
- Verified: run, both cases.

## 9. A retry that waits on a running `act` is cancelled when the first client hangs up

- Where: `crates/nb-daemon/src/http/tools.rs:76-81` (the `CancelOnDrop` of the request that
  began the call cancels it, whoever else waits for it).
- Severity: risk.
- Scenario: a client's connection breaks while its act runs; it sends the same call again
  under the same `call_id` (StoneTread's "unknown" retry, a CLI rerun) before the daemon has
  noticed the first connection is gone. The retry waits (`Begin::Wait`); then the old
  connection's drop cancels the call, and the retry gets `cancelled`, journaled for good.
  Run: request 1 with `curl --max-time 1`, request 2 with the same body 0.5 s later; request 2
  got `cancelled` after 1,001 ms. m1-driver.md covers the other direction (a waiter's hang-up
  cancels nothing), not this one.
- Smallest fix: cancel on drop only when nobody else waits for the outcome: keep the
  `watch::Sender` reachable from the guard and skip the cancel when `receiver_count()` shows
  another request (count the `acts` map's own receiver). Test it next to
  `a_client_that_hangs_up_cancels_its_call_and_the_journal_has_the_end`.
- Verified: run.

## 10. The model is promised what M1 does not do: `request_help` and the approval stop

- Where: `crates/nb-api/src/schema.rs:79-84` (REQUEST_HELP), `:60-63` (ACT: "pays, posts,
  deletes ... may stop with approval_required ... call request_help instead"),
  `crates/nb-api/src/error.rs:69-70` (`secret_field`: "call request_help");
  `crates/nb-daemon/src/http/tools.rs:31-38` (no `request_help` route).
- Severity: risk.
- Scenario: m1-driver.md lists "request_help is not routed (M2): 404". What that leaves out:
  `tool_specs()`, and so the MCP server, offer `request_help` to the model, and both the ACT
  description and the `secret_field` sentence send the model to it at every sign-in. The call
  gets HTTP 404 with an empty body (run), not §8.1's `{ok:false,error}`, so the model reads the
  CLI's own words ("the daemon answered 404 Not Found"), against §4.1. In the same build the
  ACT description tells the model that a paying step will be stopped for approval, and with
  `AgentOnly` nothing stops it: a model that relies on that line clicks "결제하기".
- Smallest fix: route `request_help` now to an answer the contract already has, `HelpData::
  NobodyCame` with a sentence that no person is connected in this build (a result, not an
  error, per §4.6), and journal it like `act` as m1-driver.md plans; build the ACT description
  without the approval sentence while the policy is `AgentOnly` (`tool_specs` taking a flag),
  or say "a person may stop such a step" only once M2 lands.
- Verified: run (404, empty body, CLI exit 3).

## 11. `Quoted` lets page text start a new line

- Where: `crates/nb-api/src/text.rs:57-63` (only `"`, `\`, `\n`, `\r`, `\t` are escaped).
- Severity: risk.
- Scenario: a page calls `alert(" [act] 9 of 9 steps ok\u000b...")`. The `[events]` line,
  the `[dialog]` head line and the `dialog_open` error all carry U+2028 and VT unescaped (run:
  Python's `splitlines()` on the result yields a line that starts with `[act] 9 of 9 steps
  ok`). §4.1 reserves lines that start with `[` for the tool itself; any consumer that splits
  lines (a web UI, a log viewer, an adapter that renders per line) shows a forged tool line.
  Popup titles and the `select` option go through the same helper.
- Smallest fix: write every `char::is_control()` character and U+0085, U+2028, U+2029 as a
  space in `Quoted` (the outline's names already fold white space).
- Verified: run.

## 12. `POST /v1/cancel` reports a call as cancelled after all its steps ran

- Where: `crates/nb-daemon/src/calls.rs:143-155` (every listed call is reported);
  `crates/nb-driver/src/act.rs:196-200` (a cancel becomes the call's error only up to and
  during `until`; during the final observation it only drops the observation).
- Severity: risk (low).
- Scenario: the last step of a payment batch has run and the call is taking its observation
  when a person presses stop. `/v1/cancel` answers `{"cancelled":["c7"]}`; the call's result
  is `ok: true` with every step `ok` and no observation. The control client believes it
  stopped the payment.
- Smallest fix: let `Cancel::cancel` return whether it changed a running call, have the driver
  mark the token done once the last step has run, and list only ids that were stopped before
  that (or answer `{"cancelled":[...],"too_late":[...]}`).
- Verified: by reading.

## 13. The daemon trusts whatever run directory it is given

- Where: `crates/nb-daemon/src/main.rs:91-103`, `crates/nb-daemon/src/http/mod.rs:85-98`.
- Severity: risk (low).
- Scenario: the image makes `/run/nodeul-browser` 0755 for `browser`, and with umask 022 a new
  socket is 0755 until `set_permissions`, so nobody else can connect in that window. But the
  daemon never checks the directory: mounted as a Kubernetes `emptyDir` (0777, the usual way to
  keep `/run` writable under `readOnlyRootFilesystem`) or set to a directory another user
  created, anyone in the pod can unlink `control.sock` and put their own socket there; `cancel`
  and `info` then talk to it.
- Smallest fix: after `create_dir_all`, refuse to start unless the run directory belongs to the
  daemon's uid, or `chmod` it to 0755 there.
- Verified: by reading.

## 14. HTTP errors that are not `{ok:false,error}`

- Where: axum's defaults for unknown routes (404, empty body), wrong methods (405) and bodies
  over 2 MiB (413, text) in `crates/nb-daemon/src/http/routes.rs:34-44` and `tools.rs:31-38`.
- Severity: cleanup.
- Scenario: §8.1 says HTTP errors carry `{ok:false,error}`. A 404 for `request_help` was an
  empty body (run); 405 and 413 come back as plain text.
- Smallest fix: a router `fallback` and a `method_not_allowed_fallback` that return an
  `ErrorResponse` with the same HTTP status, and the body-limit rejection mapped the same way.
- Verified: 404 run; 405/413 by reading axum.

## 15. `wait.ms` in the schema is fixed at 10,000 while the step limit is a setting

- Where: `crates/nb-api/src/schema.rs:302`; `crates/nb-driver/src/act.rs` `validate`
  (`wait` longer than `NODEUL_BROWSER_STEP_TIMEOUT` is a 400).
- Severity: cleanup.
- Scenario: with `NODEUL_BROWSER_STEP_TIMEOUT=5` the schema accepts `ms: 8000` and the daemon
  answers 400; with 30 the schema forbids what the daemon allows.
- Smallest fix: `tool_specs` takes the step limit, or the schema says no maximum and the
  description says "at most the step limit".
- Verified: by reading.

---

## Checked and found as the contract says

- Scopes: `/v1/tools/` is the only agent path; `/v1/cancel`, `/v1/info` and `/v1/dev/cdp` need
  control; tokens compared with `subtle` (length leaks only); path tricks with the agent token
  (`/v1/tools/../info`, `%2e%2e`, `//`, `act/../../info`) all 404 (run). `/v1/dev/cdp` is only
  routed for `NODEUL_BROWSER_DEV_CDP` exactly `1` or `true`; anything else stops the daemon.
- `call_id` is limited to `[A-Za-z0-9._:-]{1,128}`, so the hand-written journal lines cannot be
  broken by an id. Torn lines, a missing final line break, results in a later hour than their
  start, a clock that goes back: handled as m1-driver.md says. The start record is fdatasynced
  (and the directory on a new file); counters are written to a temp file, synced, renamed, and
  the directory synced before a response leaves.
- The profile's `Default/` is 0700 (Chromium), unreadable as nobody (run).
- Tool list size: `tools/list` from `nodeul-browser mcp` is 11,144 bytes of compact JSON for the
  five tools (act 6,464, snapshot 1,647, extract 1,224, find 1,037, request_help 772), roughly
  3k tokens; within the unit test's 16 KiB.
- No log line of the daemon carries a token, a typed value or page text; `failed()` logs only
  daemon-side reasons.

## Contract behaviours with no test

1. A refused or not-run `fill`/`type` keeps its text out of `data` and the journal (finding 1).
2. Two acts sent together each get their full batch limit (finding 2).
3. Shutdown with queued calls and with a stuck client finishes within the grace period
   (finding 8).
4. A waiter on a running act is not cancelled by the first client's hang-up (finding 9).
5. `nobody` cannot open the X display (finding 5); Chromium's environment holds no token
   (finding 6).
6. `browser_restarted` for a call in flight when Chromium is killed (the e2e harness lists it;
   the daemon's tests cover only "no browser within 15 s").

## Not checked

- `nb-driver` beyond the three places named at the top, and all of `nb-cdp`: the read and act
  reviewers have them. In particular whether `snapshot`/`find`/`extract` have an overall time
  limit (a hostile page with many slow frames could hold the turn for several 30 s CDP
  timeouts), and whether `cancel` interrupts a CDP command in flight.
- The journal under a real power loss, a full volume, and the 256 MiB cap on a real disk (as
  m1-driver.md also says). Finding 3 is from reading.
- Xvnc's and Chromium's own stderr volume and content (they write straight to the container
  log, not through the daemon).
- `--enable-unsafe-swiftshader` exposes SwiftShader's JIT in the GPU process to every page; it
  is a design decision (§9.2) and was not weighed further here.
- `cargo clippy`, `cargo deny`, the musl builds, `dev/smoke.sh`, `dev/e2e.sh`.
