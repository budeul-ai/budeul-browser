# R2 findings: M2 wiring (nb-daemon) and M2 driver changes

Cold review, read-only, 2026-12-04. Scope as briefed. No test was added. In the review
target dir (`CARGO_TARGET_DIR=target/r2-wiring`), `cargo test -p nb-daemon` passes: 90 tests.
nb-driver line numbers are as read; others were editing that crate meanwhile, so lines may
have moved. Function names are given with them.

Counts: critical 0, major 2, minor 6.

1. **major**: after a dismiss, the kept mouse release still clicks the element. The
   driver's click is real input that a person's browser would never send.
   - Where:
     - `crates/nb-driver/src/model.rs:53-60` (the doc of `Unreleased`) and `:1225-1237`
       (`javascriptDialogClosed`);
     - `crates/nb-driver/src/dispatch.rs:46-55`;
     - `crates/nb-driver/src/element.rs:1437` (`mouse`, `later`) and `:1449-1470`
       (`released`).
   - Scenario:
     - A page opens `confirm()` on `mousedown` and does its work in the `click` handler.
       The fixture `fixtures/r1/dialog-mousedown.html` is built this way: "주문 취소"
       opens the confirm on mousedown, and its click handler is separate (line 36).
     - The agent runs `click`, then `dialog dismiss`. When `javascriptDialogClosed`
       arrives, the kept left-button release is sent at the press point, so the page gets
       `mouseup` and then `click`, and the click handler runs. The agent's "no" is
       overridden.
     - With a real mouse, the native dialog takes the release, so the page sees no click
       whatever the answer. The e2e intent at `crates/nb-e2e/tests/e2e/dialogs.rs:209-212`
       ("no click follows it") is that real-user behaviour.
     - The builder measured the click: m2-control.md A8 table and `v8.out` show
       `클릭 1`. The builder listed it as an unavoidable deviation. It is avoidable: the
       same table shows that a release with the right button at the same point gives
       `mouseup` and `auxclick` and no `click`.
     - The release is a point, not the element. If the page changed under the point
       while the dialog was open (the button removed, a modal shown), the builder's
       "elsewhere" row applies: the `click` goes to the common ancestor.
   - Fix: send the kept release as a right-button (or middle-button) release at the press
     point, at least after a dismiss. Re-run the builder's checks with it: `누름 1, 뗌 1`,
     no button held, the next left click works, and no `contextmenu`.
   - Confidence: traced through the code; the click itself was measured by the builder.

2. **major**: a picture taken after a person hands back can show what they typed.
   - Where:
     - `crates/nb-daemon/src/control.rs:394-398` (`picture_before`) and `:452-457`
       (`close_span`);
     - `crates/nb-driver/src/act.rs:227-240` (`pictured_before`) and `:333-340` (the
       "after" picture, gated only by `agent_has_it`).
   - Scenario:
     - On `request_help`, a person takes control and types a card number or a one-time
       code into an unmasked field. Card fields are often `type=tel`, and design
       §11 (`docs/design.md:999`) names the OTP case. The person then hands back, with
       the value still on the screen.
     - `close_span` sets `no_picture`. The agent's next `act` takes the flag through
       `picture_before()`, so only that act's "before" picture is skipped.
     - That act's "after" picture is taken. Unless the act cleared or left the page, it
       shows the value. Every later act on the page takes both pictures.
     - The JPEGs stay in `/data/trace/<hour>/` for 7 days. The text path never shows these
       values: the outline writes `secret value=<hidden>` (`render.rs:10-11, 293`) and
       scrubs them out of other names (`tree.rs:213-234`). So the pictures leak what the
       outline is built to hide.
   - Fix: once a person has typed, keep both pictures off until that tab's top document
     changes (a new `loaderId` or a commit), not for one call. Or cover the boxes of
     secret fields that hold a value before the picture is kept.
   - Confidence: traced through the code.

3. **minor**: within an hour, the trace's size cap does not hold. Each record line has no
   size limit, and the text in it partly comes from the web page.
   - Where:
     - `crates/nb-daemon/src/trace.rs:326-343` (`put`: when the trace is full, it drops
       the pictures but always writes the line);
     - `crates/nb-daemon/src/http/tools.rs:184-213` (`leave_trace`);
     - `crates/nb-api/src/tools/mod.rs:88-90` (`caller`, no limit);
     - `crates/nb-api/src/control.rs:405` (`approved_by`, no limit; it reaches the record
       in the receipts).
   - Scenario:
     - A page calls `history.replaceState` with a URL near Chromium's 2 MB cap. Every
       `act` on it then writes `url_before` and `url_after`, about 4 MB per record line.
     - `caller` can add up to the 1 MiB body limit per call, through `agent.sock`, which
       is 0666.
     - `sweep` only gives up hours older than the current one (`trace.rs:305`), so the
       current hour grows without bound. For example, 300 acts in one hour put about
       1.2 GB on `/data`, past the 1 GB cap.
     - If the journal shares that volume, a full disk makes the fdatasync'd start record
       fail, and every tool call is refused with "the call journal ... cannot be used"
       (`tools.rs:139-143`). Profile writes (cookies) fail too.
   - Fix: cut `url_before` and `url_after` (for example to 2 KiB) and bound `caller` and
     `approved_by` in nb-api, as `CallId` is bounded. Count record lines against the cap
     with a small extra allowance for the hour.
   - Confidence: traced through the code. The existing test
     `over_its_size_the_trace_gives_up_its_oldest_hour` shows that lines are written past
     the cap by design.

4. **minor**: on TCP, agent calls can hold every connection and shut out a person's `take`
   and the health probe.
   - Where:
     - `crates/nb-daemon/src/http/serve.rs:165-180` (the accept loop waits for a permit
       when every connection is in a request);
     - `crates/nb-daemon/src/http/access.rs` (no budget per scope);
     - `crates/nb-daemon/src/control.rs:313-341` (`ask_for_help`).
   - Scenario:
     - In the cluster, the adapter reaches the browser pod over TCP with the agent token.
       64 calls can be in flight at once: `act`s waiting up to 120 s for the turn, or
       `request_help` calls held up to HELP_TIMEOUT (600 s by default, 86,400 s at most).
     - Then the accept loop stops accepting. New TCP connections get no answer until one
       of those calls ends: `/healthz`, the viewer's WebSocket upgrade, and
       `POST /v1/control/take` with a live token or the control token.
     - Taking control is how a person stops the agent, and a liveness probe that sees no
       answer restarts the pod.
     - The existing test `at_the_cap_a_new_connection_waits_while_every_one_is_in_a_request`
       proves the wait.
   - Fix: in `authorize`, count agent-scope requests in flight per listener. Refuse those
     beyond a share (for example 16 of 64) with 503, so control-scope calls, live tokens
     and public paths always find room.
   - Confidence: the mechanism is proved by an existing test; the agent's side is traced.

5. **minor** (hot path): the awaited "before" picture.
   - Where:
     - `crates/nb-driver/src/act.rs:227-240` and `:264`;
     - `crates/nb-driver/src/picture.rs:37-40` and `:118-124`;
     - `crates/nb-driver/src/steps.rs:116` and the other calls to `self.front(tab)`.
   - Cost: about 45 ms per traced `act`, by the builder's measurement. It sits on the
     request path, against design §11 (`docs/design.md:993-995`: reduced size, written
     off the request path). The capture is of the full viewport, not reduced.
   - Scenario:
     - An `act` whose `tab` is not the one in front: the picture is asked for before the
       first step's `front(tab)`. Per `picture.rs:26-27`, a hidden tab does not draw, so
       the call waits the full 150 ms `BEFORE_WAIT` and gets no picture.
     - It also leaves a capture pending on that tab. Chromium answers it on the first
       frame after the step brings the tab forward, which is the frame-holding effect
       that m2-control item 18 found.
   - Can it be skipped or not awaited:
     - Skip it when `state.front` is known and is another tab.
     - Without the wait, the picture shows the step's result, so it can't simply stop
       being awaited. But when the act's tab is the one the previous `act` ended on, and
       nothing ran in between (no other call, no person, the same page stamp and URL),
       that act's "after" picture can serve as this act's "before" at 0 ms. It is also
       the truer "before": the agent decided from the observation read beside it.
     - Keep the awaited capture for every other case. A smaller capture (a `clip` with
       `scale`) is design-conformant, but its saving was not measured.
   - Confidence: read only, plus the builder's measurement.

6. **minor**: one picture that never comes holds up the trace queue for up to 5 s. Behind
   it, lookups wait and people's records can be dropped.
   - Where: `crates/nb-daemon/src/trace.rs:121-140` (`run`), `:90-93` (`hand`) and
     `:106-116` (`find`).
   - Scenario:
     - `run` handles jobs one at a time and awaits each act's pictures, `PICTURE_WAIT`
       (5 s) at most. An "after" picture of a tab that is still on its way to a slow page
       can time out (`picture.rs:26-27`).
     - Each such act costs the queue up to 5 s. `GET /v1/trace/...` waits behind all
       queued jobs, up to 32 x 5 s. With a full queue, `hand` drops act records and
       `HumanSpan` records alike. The span is the only record of a person's time (§11).
   - Fix: write each act's record when its pictures arrive, in its own task, so one slow
     picture holds up only its own record. Keep `Find` and `Human` off that path: give
     them their own channel, or send them with `send().await` instead of `try_send`.
   - Confidence: traced through the code.

7. **minor**: a controller live token past its TTL can still take the browser.
   - Where: `crates/nb-daemon/src/http/access.rs:85-90` (`person()` calls
     `self.live.check`) and `crates/nb-live/src/token.rs:135-145`.
   - Scenario:
     - `check` accepts an expired token while a connection opened with it is still open.
     - A person mints a controller token with a short TTL and leaves the viewer open. A
       copy of the viewer URL (the fragment is in that browser's history or a pasted
       link) keeps the power to `take` over TCP after the TTL, until that viewer closes.
   - Fix: use the freshness check (`check_to_open`) for `take`, and keep the grace for
     `release` only. If the grace is meant for `take` too, write that in m2-plan.
   - Confidence: read only. I read nb-live's token rules, not its connection tracking.

8. **minor**: `preflight` cannot be cancelled and is not told about shutdown.
   - Where: `crates/nb-daemon/src/http/review.rs:35-48`
     (`app.driver.preflight(&request.call_id, args, &Cancel::new())`).
   - Scenario:
     - A preflight waits for the turn behind a long `act` (up to 120 s) or for a
       restarting browser (up to 15 s), then holds the turn while it reads the page.
     - It is not in `Calls`, so neither `POST /v1/cancel` (all) nor the `calls.close()`
       in `main.rs` reaches it.
     - At shutdown the 1 s drain cuts it, so the gateway sees a reset instead of
       "the browser service is stopping", which m2-plan asks of stopped calls.
   - Fix: register the preflight in `Calls` as an unjournaled entry, or pass a `Cancel`
     tied to the shutdown signal.
   - Confidence: traced through the code.

## Checked and found sound

- Access per listener:
  - `agent.sock` serves `/v1/tools/` only and refuses the live and control paths.
  - `control.sock` serves everything.
  - On TCP, the agent and control tokens serve their scopes, and live tokens are accepted
    on exact-match `PERSON_PATHS` only.
  - `limit_body` sits inside `authorize`.
  - A viewer token refused on take and release.
  - Event payloads go to the control scope only.
  - `/v1/screenshot` is refused while a person has the browser.
- Live routes on TCP with no TCP tokens match m2-plan, which is newer. They conflict only
  with the M0 sentence of design §8.4. Only the control scope can mint a live token, so
  nothing opens without the operator.
- Secrets:
  - The approval token is taken out before the journal fingerprint (only "+approval" is
    recorded) and is not in the trace.
  - Logs carry ids only, live token ids included (`gate.rs`).
  - The trace directory is 0700 and its files 0600.
  - The call id is hashed for file names, picture names are checked (no traversal), and
    `find` checks the call id inside the record against hash collisions.
- The HTTP server:
  - head and body limits;
  - a 413 that drains the body first;
  - oldest-idle eviction;
  - SSE held as in-request, with no timeout and no eviction;
  - upgraded WebSocket connections leave the pool;
  - SSE streams end at shutdown.
- Cancel precedence: PAST_STEPS, then STOPPING, then BROWSER_GONE.
  - The `past_steps` compare-and-swap reports a late cancel as not cancelled.
  - A cancel before it still stops the call.
  - Stopped calls say the service is stopping.
- Start-up and shutdown:
  - Shutdown runs in this order: `calls.close`, events, browser (7 s), display (1 s),
    then servers drain (1 s).
  - New calls during shutdown get `Begin::Stopping`.
  - Directory ownership and modes are checked at start.
  - A bad setting exits with code 2.
- Settings: the names, defaults and ranges in `config.rs` match the m2-plan table (help,
  idle, approval TTL, trace, guard).
- The "before" picture's wait is bounded. A picture that is late is dropped, never kept
  stale.
- `picture_before` is consumed only by an act that gets its turn and its tab.
- Key releases kept after a keydown dialog are harmless. Default actions happen on
  keydown, not keyup.
- `[still loading]` rendering: read briefly; nothing found.

## Not reached

- The internals of nb-live: the relay and the tracking of connections per token. Another
  reviewer has them.
- nb-guard's rules and `judge()`.
- The driver's `arriving` and `[still loading]` logic, beyond the rendering.
- `http/people.rs`, `http/tests.rs`, and `marks.rs` (the counters for ref numbers).
- `browser.rs` restart paths in depth.
- Anything that needs a running browser: no container was started, so findings 1, 2 and 5
  rest on the code and on the builder's measurements.
