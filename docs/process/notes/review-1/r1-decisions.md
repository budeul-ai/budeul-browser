# R1 decisions (coordinator, 2026-12-04)

How the findings in `docs/process/notes/review-1/r1-findings-{read,act,daemon}.md` are to be handled. Fix
every bug and risk unless the finding is shown to be wrong; for each finding write one line
in `docs/process/notes/review-1/r1-response-driver.md` (fixed how and which test pins it, or not fixed with
the evidence). The decisions below settle the ones that needed a choice.

## Coordinator's own changes (not from a reviewer)

C1. Middle steps of a batch do not wait for the 300 ms quiet window. After the barrier, if
    no navigation was asked for and the page showed no activity since the action began (no
    request started, no DOM change reported), the next step starts at once. If it showed
    activity, wait for 100 ms without activity (3 s at most), then go on. The last step of
    a batch, and a step followed by an observation, keep the designed windows (300 ms; 500
    ms after `load`). The observer's first report after an action must reach the daemon
    before the barrier is over (no coalescing delay on the first report). Pin with settle
    tests in virtual time and measure an 8-step fill batch on form-post before and after.
C2. A top document that commits at a refused address (after a redirect, or a navigation the
    page started itself) is not shown: the tab is sent to `about:blank` and the call reports
    `blocked_url` naming the address. Judge by the committed URL's host and, where the model
    already receives it, by the response's remote IP address (this also catches a host name
    that resolves to a private address). A frame whose document is at a refused address is
    left out of captures, and its `iframe` line says so. Loopback is allowed only under
    `BUDEUL_BROWSER_ALLOW_LOOPBACK=1`, as for `goto`.
C3. A pending out-of-process frame that is left out of a capture gets a note on its
    `iframe` line ("still loading").
C4. `Runtime.enable` on every session stays in this build. It is recorded with
    `navigator.webdriver` under the owner's open decision on automation signals and both
    are measured in M3. Do not add anything that hides either.

## Daemon and API findings

D1. Typed text on disk and in results (daemon finding 1). (a) A step refused with
    `secret_field` never has its text echoed: the response's step line and `data` carry
    `<hidden>` in its place, and nothing on disk holds it. (b) Any echoed step text is cut
    to 40 characters followed by `… (N chars)`; the model knows what it sent, and long text
    echoed back costs tokens twice. (c) The journal keeps a hash of the arguments for the
    `call_conflict` check, never the arguments themselves. (d) `/data/journal` is 0700 and
    its files 0600, owned by the daemon's user; same for the counters file. Add an e2e or
    unit test that greps the journal directory for a refused password.
D2. X display (daemon finding 5): Xvnc requires an authority cookie (`-auth`), the cookie file is
    readable by the daemon's user only, and only the daemon's children (openbox, Chromium)
    get `XAUTHORITY`. A test proves another user cannot open the display.
D3. Time limits (daemon finding 2): a call's clock starts when it gets its turn. Time spent
    waiting for the turn has its own limit (the batch maximum, 120 s) and ends with
    `timeout` saying another call was running.
D4. A result after the steps ran is never replaced by a retry-inviting error (daemon finding 3).
    Reserve ref, snapshot and tab numbers ahead in blocks, written before they are handed
    out, so no write is needed when a call ends; a failed reservation refuses the call
    before any step runs. When a call's task dies after it began, the answer says the
    outcome is unknown and to look at the page before repeating; it does not say "retry".
D5. Error sentences (daemon finding 4): bring every code's sentence and next step in line with
    design §4.9 and the decisions file. In particular: `cancelled` says not to redo the
    steps unless asked; an `act` from before a restart says its outcome is unknown and to
    take a snapshot first, and does not say the tabs are gone (they are restored);
    `timeout` does not ask for a snapshot the result already has; `not_editable` on a div
    listbox says to click the option.
D6. Children's environment (daemon finding 6): Xvnc, openbox and Chromium are started with an allow-listed
    environment; no `BUDEUL_BROWSER_*` token variable or token path reaches them.
D7. HTTP server limits (daemon finding 7): header read timeout, a cap on open connections and on request body
    size, an idle timeout for kept-alive connections; all small constants, documented.
D8. Shutdown is bounded (daemon finding 8): on SIGTERM running and queued calls are cancelled at once and the
    whole stop takes at most 10 s (the design's limit), whatever clients are connected.
D9. (daemon finding 9) A hang-up of the first client does not cancel a call that another request with the
    same `call_id` is waiting on; the waiter adopts it.
D10. Text from the page inside quotes (daemon finding 11): every C0 and C1 control, U+0085, U+2028, U+2029 and
    the bidirectional controls are escaped, so page text cannot start a line or reorder one.
D11. (daemon finding 10) `request_help` and the approval stop in the tool descriptions stay as they are; M2
    delivers both. Until then the daemon answers `request_help` with a proper error body
    rather than an empty 404.
D12. Daemon findings 12 to 15 (cancel reporting a call that had finished, the run
    directory being trusted, HTTP errors that are not `{ok:false,error}`, `wait.ms` fixed
    at 10,000 in the schema): fix as the reviewer proposes.

## Read-half findings (`r1-findings-read.md`)

Fix all sixteen as proposed unless one is shown wrong on real Chromium. Several rest on
Chromium behaviour the reviewer did not confirm: confirm each on the dev container first
and record what Chromium 156 does (n and method) in the response file. Choices:

R1. Ref cap (finding 1): evict the least recently shown ref, never one issued or shown in
    the current call.
R2. Detached sessions (finding 2): when a session detaches, its pending commands fail at
    once, and a capture's interrupt check also ends on a document change. Reproduce with a
    cross-origin iframe removed mid-capture.
R3. `visibility` (finding 3) joins the styles the capture reads; the harness side adds a
    fixture with a CSS-only `:hover { visibility: visible }` menu and an e2e case.
R4. Secret values in computed names (finding 4): no name, value, hint, cell or row text may
    carry a secret field's value. Check on Chromium what a label, a table cell and a button
    that contain a `cc-number`, `cc-csc` or `one-time-code` input are named, with a typed
    value, and pin the masking with a recording.
R5. Oversized CDP message (finding 5): the reader skips a message over the limit to the
    next NUL with bounded memory and carries on; and whenever the CDP connection ends while
    the Chromium process lives, the supervisor kills and restarts it.
R6. Page text cannot look like the tool's own lines or carry control characters, on every
    path (outline names and hints, titles, dialog messages, addresses, download file names,
    `extract` text, `find` context): one sanitising function, used everywhere page text is
    written, and a page line in `extract text` that begins with `[` is escaped. This and
    D10 are one piece of work.
R7. A capture restarts at most three times; after that the result carries a note that the
    page kept changing.
R8. Tests that cannot fail (the secret test in `find.rs` and any other found): fix.

## Act-half findings (`r1-findings-act.md`)

Fix all twenty-two as proposed unless one is shown wrong on real Chromium; the reviewer's
six probe tests are in
`/private/tmp/claude-501/s/554881358648/scratchpad/nb-review/crates/nb-driver/src/review_tests.rs`
and move into the crate's tests. Choices:

A1. Secret fields (finding 1): no text the agent sends may land in a secret field, whatever
    moves the focus. Check where the text will go after `focus()` and again at every unit
    of input (each key, each run of text after a key). In addition, while the agent types,
    a listener in the isolated world cancels input aimed at a secret field, so a focus
    change the daemon has not seen yet cannot let a character through. Prove it with pages
    for: a field that becomes `type=password` on focus; a field that advances the focus to
    a password field after N characters; an id field where Enter or Tab moves to the
    password field. A step stopped this way is `secret_field`, and D1(a) applies to it.
A2. Barrier (finding 2): round-trip the tab's top session and the session of the frame
    that received the input, nothing else, and stop waiting when the call is cancelled. A
    step that never began is reported as not run, not as failed.
A3. Navigation steps wait for the top frame only (finding 3): a frame that is still loading
    does not hold `goto`, `click` or any other step and never makes it fail; the quiet
    window with its cap covers what frames do. The top frame's navigation events are kept
    apart from the frames' so that many frames cannot push them out of the log.
A4. Conditions (finding 4): `until` and `wait` are checked only against a page that is not
    in the middle of a navigation the step caused; while one is pending they wait for it.
    The wait after the condition is not thrown away. `wait ms` up to the step limit works,
    and its error names the limit that applied.
A5. Policy seam for M2 (finding 5): (a) who has control is asked again between steps and
    before the final observation; when a person has taken control the batch ends after the
    current step with `human_in_control`, the steps not run listed, and no observation.
    (b) Every state-changing path consults `before_step`, `tab new` with no tab open
    included. (c) A `type` whose text contains Enter consults the guard for the Enter as a
    separate unit, with the focused element at that moment. (d) The facts given to the
    guard (role, name, text, form, origin, address) are read from the live page in the same
    round trip as the step's own check of its target, not taken from the last capture; an
    approval decision must be about what is about to be clicked. (e) The `dialog` step's
    facts carry the dialog's kind and message.
A6. A ref is used only for the element the model saw: before acting, the live element's
    role and name are compared with what the ref recorded; on a mismatch the element counts
    as replaced (rebinding rule, else `stale_ref`).
A7. Rebinding applies to every step of a batch, the first included, under the same rule
    (exactly one candidate with the same name and a compatible role). The notes and the
    design are brought in line with this.
A8. `check` with `false` on a radio button fails with `not_editable` and says to choose
    another option. No step may leave a mouse button or key pressed, whatever opens or
    fails in between (dialog on press, cancel, timeout).
A9. A batch whose tab is closed by the page stops; later steps are not run and never go to
    another tab. The error is `not_found` and names the tab.
A10. Text conditions match what the page shows (names and static text), not the values of
    editable fields, so text the agent typed does not satisfy a wait. A text wait on a busy
    page checks at most once per 100 ms.
A11. Refused addresses reached by redirect or by the page: C2 stands (after the commit, by
    address and remote IP). Intercepting document requests with `Fetch` is noted as the
    stronger option for later; sub-resource requests are out of reach of either, and the
    pod's network policy remains the control for requests that are never shown.
A12. C1 revised after the reviewer's objection: in the middle of a batch, `fill`, `type`
    without Enter, `hover` and `scroll` are followed by the barrier only. Every other step
    is followed by the barrier, 50 ms, and a second barrier round trip; then, if no
    navigation was asked for and the page showed no activity, the next step starts, and if
    it showed activity the wait is 100 ms without activity (3 s at most). The last step and
    any step followed by an observation keep the designed windows.

## Who fixes what (two fixers work in the tree at the same time)

- Driver fixer (the driver implementer, resumed): `crates/nb-driver/`, `crates/nb-cdp/`,
  `crates/nb-api/`, and in the daemon only `journal.rs`, `marks.rs`, `http/tools.rs`.
  Items: C1-C3, A1-A12, R1-R8 (R5: the reader part), D1(a)(b)(c), D3, D4, D5, D10, the
  `wait.ms` schema item of D12. May add fixture pages under `fixtures/r1/` only.
- Daemon fixer (new): the rest of `crates/nb-daemon/` (`display.rs`, `browser.rs`,
  `main.rs`, `config.rs`, `calls.rs`, `http/mod.rs`, `http/routes.rs`, `http/access.rs`).
  Items: D1(d), D2, D6, D7, D8, D9, D11, the rest of D12, R5 (the supervisor part).
- Each writes its own response file: `docs/process/notes/review-1/r1-response-driver.md`,
  `docs/process/notes/review-1/r1-response-daemon.md`. Containers: driver fixer `budeul-browser-dev`
  (17310), daemon fixer `budeul-browser-dev2` (17313). The harness side is running
  `dev/e2e.sh` (`budeul-browser-e2e`, 17312) in between.
