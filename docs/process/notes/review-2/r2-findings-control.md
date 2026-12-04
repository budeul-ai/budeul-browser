# R2 findings: control state machine and request_help

Reviewer: cold read, 2026-12-04. Area: `nb-daemon/src/control.rs`, `http/help.rs`,
`http/control.rs` (routes, SSE), `events.rs`, `gate.rs`, `rules.rs`, `calls.rs` as far as
help uses it, `nb-driver` `policy.rs` and its callers (`lib.rs`, `act.rs`, `steps.rs`,
`wait.rs`, `dispatch.rs`), `nb-api/src/control.rs`.

"Proved" means a probe test written in a scratch copy of the tree (never in this tree), run
with `CARGO_TARGET_DIR=target/r2-control`, then deleted with the copy. Line numbers are from
the tree as read on 2026-12-04 around 11:10. The daemon runs on a current-thread runtime
(`main.rs:65`), so a "race" below means an interleaving at an await point.

1. **major** · `nb-driver/src/act.rs:308` (with `act.rs:296-335`, `wait.rs:185-225`,
   `steps.rs:812-910`, `model.rs:660`)
   Scenario: AGENT, `act [wait 2000, wait 100]`. A person takes the browser 0.5 s in, and while
   they hold it an alert opens ("인증번호 482913"). Result: the `wait 2000` runs on to 2,000 ms
   (nothing wakes a step's wait on a take), then the call stops with `human_in_control`, and
   its text and `data.events` carry `[events] dialog: alert "인증번호 482913"`. The cause:
   `take_events()` runs at line 308 while the person still holds the browser. Notes are
   cleared only by `person_drove`, which runs after the hand-back, so every page event of the
   person's time up to the end of the current step goes to the model. That covers dialog
   messages, popups with title and URL (an OAuth popup's `?code=` URL included), downloads
   and blocked URLs. The same goes for a `wait {text}` or an `until`: it keeps capturing the
   page in HUMAN for up to the step limit (10 s). Its timeout text gives the person's page
   title and URL ("the page is "…" at http://…"; proved, see 4). After a failed step,
   `observe()` reads the whole page in HUMAN (line 324, `cancelled` is false for `timeout`)
   and line 332 then throws the read away.
   Fix: drop the events and redact the step and `until` errors whenever the call ends
   because a person has or had the browser. Do the final `taken()` check before
   `take_events()`. Let `Inner::wait` also wake on a control change (a `Notify` on the
   policy), so a take ends the current wait at once.
   Sure: proved (probe `r2_probe_what_happens_in_the_person_s_time_reaches_the_act`, output
   quoted above).

2. **major** · `nb-daemon/src/http/help.rs:79-82` against `nb-driver/src/lib.rs:393-412`,
   `lib.rs:431-436`, `act.rs:482-488`, `control.rs:387-392`
   Scenario: HELP_REQUESTED. The agent calls `snapshot`, which is allowed in this state and
   advertised for it. Its capture is still running (a loading page waits up to 10 s) when a
   person takes, types a one-time code into a non-secret field and releases. At the release
   the help task wakes first and calls `control.handed_back()`. That is a consume-once flag,
   and `help()` reads it outside the driver's turn. It then calls `person_had_browser()`.
   When the snapshot finishes, `Inner::read` asks `hear_of_a_person`, gets `None` and returns
   the outline captured in HUMAN, values typed in non-secret fields included. Its refs were
   issued after the help's `forget_all`, so they stay live. The same happens to an `act`
   admitted before the request, if the take and release fall inside one step: `taken()` sees
   AGENT and no span, so the remaining steps run on the page the person changed and the
   result has no `[control]` line.
   Fix: give `Control` a person epoch, bumped on every entry into HUMAN or PAUSED. A call
   records it at admission and compares it at every later check (`read`, `taken`). Keep the
   consume-once flag only for who prints the `[control]` line.
   Sure: traced through the code, not run (the path needs a browser and a daemon together).

3. **major** · `nb-driver/src/steps.rs:481-520`, `act.rs:731-747`, `nb-daemon/src/rules.rs:47`
   Scenario: AGENT, `act [type "abcdefghij", …]`. A person takes the browser as the step is
   asked about, before its first key. Result: all ten keys still go to the page (probe:
   `["key a" … "key j"]`), then the batch stops. `type` sends one unit per character or run,
   each after a round trip, with no control check between units. A long text keeps typing for
   seconds into whatever the person has focused. A secret field is still refused through
   `takes_typing`; an OTP box or a message box is not, and an Enter unit there is only judged
   by the approval guard. The same gap lets a `click` whose target lookup awaited across the
   take press after the take. In that case the guard's facts, and an `approval_needed` event,
   describe the person's page.
   Fix: ask `policy.admit(Act)` in `Run::guard` and before each unit in `type_text` (one
   atomic read). Stop the step with `human_in_control` and send nothing more.
   Sure: proved (probe `r2_probe_typing_goes_on_after_a_take`).

4. **minor** · `nb-driver/src/lib.rs:344-362`
   Scenario: an `act` holds the turn (here waiting for a browser). The person takes, then the
   agent calls `snapshot`. Result: the snapshot is refused with `human_in_control` only after
   15 s, when the act gives the turn back. Design §6.1 says calls are refused at once and do
   not queue ("곧바로 … 줄을 서지 않는다"), and m2-control.md claims "at once and without a
   turn". `enter` takes the turn lock before `admit`. In HUMAN the wait is up to the current
   step (10 s), plus popups (2 s) and the observe, and up to `TURN_WAIT` (120 s) behind
   queued calls. A call sent in HUMAN whose turn comes after the release runs instead of
   being refused. With a `goto` or `press`, that acts on the page the person left; with refs,
   it fails `stale_ref`.
   Fix: call `policy.admit(tool)` before `self.turn.lock()` too, and keep the check after it.
   Together with the wake in 1, the interrupted act frees the turn at the take.
   Sure: proved (probe `r2_probe_a_refusal_in_human_waits_for_the_turn`: refused after
   `15s`).

5. **minor** · `nb-api/src/tools/act.rs:532-547` (with `nb-driver/src/act.rs:332-335`)
   Scenario: AGENT, `act [wait {text: "로그인 완료"}, …]`. The person takes during the wait,
   and the step times out in HUMAN. Result: `error.code` is `human_in_control`, but the text
   has no `[stopped] human_in_control` line, because `account()` leaves it out when a step
   failed. The model reads only `timeout: "로그인 완료" did not appear within 10 s; the page is
   "문의 양식 (POST)" at http://127.0.0.1:18080/form-post.html … decide the next step from the
   page in this result`. So it is told to go on from a page it may not touch. This goes
   against §6.1: "그 act의 결과는 … human_in_control로 끝난다".
   Fix: when the call's error is `human_in_control` or `paused` and is not the failed step's
   own error, still write the `[stopped]` line, and say the step ended because a person took
   the browser.
   Sure: proved (probe `r2_probe_a_step_that_times_out_in_the_person_s_time`).

6. **minor** · `nb-daemon/src/http/help.rs:62-69`, `http/tools.rs:93-96,150-180`,
   `calls.rs:218-270`
   Scenario: PAUSED. `request_help` with id h1 gets `paused`. After `resume`, h1 again gets
   `paused`, replayed from the journal, and nobody is asked. The same happens to `act` a1
   refused in HUMAN: after release, a1 replays `human_in_control` for 24 h. A refusal by
   control state did nothing, yet it is journaled with a start record (fdatasync) and a
   result. A StoneTread retry of an `unknown` call under the same id is therefore stuck, and
   every refused poll in HUMAN costs a synced journal write.
   Fix: check `control.admit` in the `act` and `request_help` handlers before
   `calls.begin`, and answer a refusal unjournaled. A refusal that races past this check
   stays journaled, which is safe.
   Sure: proved (probe `r2_probe_a_refused_help_is_refused_again_after_resume`).

7. **minor** · `nb-daemon/src/calls.rs:46-57` with `control.rs:377-380`
   Scenario: HELP_REQUESTED, and the agent's connection drops (a client timeout, or a proxy
   idle timeout shorter than the 600 s wait). The last waiter is gone, so the call is
   cancelled and the request withdrawn at once (`help_withdrawn`), even when a person is
   about to take. The client's retry under the same id then gets `cancelled` ("do not run its
   steps again unless you are asked to"), so the agent will not ask again. Help is journaled
   so that "a retry does not call a person twice", but because of this a retry never joins.
   Fix: for `request_help`, when the last waiter leaves, keep the request for a short grace
   (for example 30 s) before withdrawing, so that a retry under the id joins it.
   `POST /v1/cancel` still withdraws at once.
   Sure: proved (probe `r2_probe_a_retry_after_a_hang_up_does_not_join_the_help`).

8. **minor** · `nb-daemon/src/control.rs:510-519`
   Scenario: HELP_REQUESTED, a person takes, then the help call is cancelled (hang-up or
   `/v1/cancel`). `withdraw` drops `detail.help` but publishes nothing, because the state
   stays HUMAN. `GET /v1/state` loses `help`, but a client that follows `/v1/events` keeps
   showing "the agent asks: …" until the release. When the person then hands back with a note,
   the note reaches nobody.
   Fix: publish an event when a request ends without a state change (for example
   `help_ended {outcome: withdrawn}`).
   Sure: proved (probe `r2_probe_a_withdrawal_after_a_take_is_not_published`: no event).

9. **minor** · `nb-daemon/src/control.rs:252-271`, `http/access.rs:84-90`, nb-live
   `token.rs:179,190-193`
   Scenario: a person takes with controller token T (10 min TTL by default). T expires while
   they hold the browser, and their WebSocket drops (a page reload or a network blip). The
   reconnect is refused (`check_to_open` needs a fresh token), and T is then forgotten, since
   it is expired and has no connection. `release` with T gets 401. A new token cannot `take`
   (409 in HUMAN) or `release` (403, not the holder). The person has no view and no way to
   hand back. The browser stays HUMAN until the idle limit (10 min), and a help request ends
   `left_idle` instead of `handed_back`, losing the note.
   Fix: keep the holder's token valid for `release` and for reopening its own view while it
   holds input, or extend its expiry at `take`.
   Sure: traced through the code (nb-live's lookup read, not run).

10. **minor** · `nb-api/src/control.rs:158-166`
    `ControlAction` is used by no crate (no `use` anywhere in `crates/`). It is a dead wire
    type that suggests a `POST /v1/control/{action}` route that does not exist.
    Fix: remove it, or use it in the route.
    Sure: grep.

## Checked and found sound

- Transition table: exactly the §6.1 transitions plus PAUSED→HUMAN. Every other transition
  is 409 `wrong_state`, and a release always goes to AGENT (decision 3).
- `take`, `release`, `pause`, `resume`, idle expiry, help timeout and `withdraw` all decide
  under one mutex. State and holder change in the same critical section. `nobody_came` and
  `withdraw` re-check the state and the request number, so a timer that fires after a take or
  a cancel does nothing.
- No lost wake-ups: `helped` and `watch_for_idle` enable their `Notified` before they look.
  The idle timer is re-armed from `input_at` on every wake, and a new take resets `input_at`.
- Release by a non-holder: a live token that does not hold gets 403, and a token on a take
  that had no token gets 403. Viewers are refused at the access layer. nb-live also needs the
  `controller` role before `may_send`.
- Two `request_help` calls: the second id is refused in HELP_REQUESTED, and the same id joins
  the wait. Answers are keyed by request number.
- Cancel and shutdown: before a take the request is withdrawn and the state returns to AGENT.
  After a take the person keeps the browser. A call stopped by shutdown says "the browser
  service is stopping". A restart starts in AGENT, and a help call from before it answers
  `browser_restarted`.
- The kept mouse or key release (`dispatch.rs:49-55`) is sent only in AGENT, synchronously
  after the check (`Cdp::send`), so it cannot slip into HUMAN on this runtime.
- Help holds no turn, and the long-pending request is not evicted by `serve.rs` (it is inside
  a request).
- Events: subscribing happens before the first byte. A slow reader is bounded by the 256-slot
  bus and told with `lagged`. Streams end at shutdown and on eviction. Events go to the
  control scope only. The logs carry no labels or messages.
- The `[control]` line, the help note and the labels go through `PageText`/`Quoted`. Nothing
  the person typed reaches the line or the error messages, apart from findings 1, 2 and 5.
- Trace pictures: none in HUMAN, and no "before" picture for the first act after a person
  held input. The screenshot route re-checks the state after its capture. A take plus a
  release inside a 30 ms capture is not caught, but that route is control scope, not the
  agent.
- Per-call cost: `admit`, `handed_back` and `picture_before` are atomics on the fast path, and
  no lock is held across an await in control code.

## Not done

- No run against a real Chromium or container. Findings 2 and 9 are traced through the code
  only.
- The nb-live relay's own check-then-forward window (`may_send`, then the write to Xvnc) was
  not read closely.
- Preflight and approvals (`http/review.rs`, nb-guard) under a take were not reviewed beyond
  the `enter(Act)` admission.
- `/v1/dev/cdp` (dev only) bypasses the control state. Not reviewed.
- The CLI and MCP side of `request_help` timeouts (nb-cli) was not reviewed.
