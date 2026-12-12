# Design spec, part B: driver internals, performance, repository, build and test (main session decisions)

Same labels as part A: FACT (verified, source), DECISION, OPEN, TARGET (goal, not measured), RISK.
Sources for FACTs here: research-cdp.md in this directory (Chromium 158 source, agent-browser v0.45.0, Playwright main), the probe page, and the environment check of 2026-12-03.

## B1. Connection to Chromium

- DECISION: the daemon launches Chromium with `--remote-debugging-pipe` and is its only DevTools client. No `--remote-debugging-port`.
- FACT: Chromium reads commands on fd 3 and writes on fd 4; each message is JSON ended by one NUL byte; the pipe attaches to the browser-level target, flat sessions and `Target.setAutoAttach {flatten: true}` work over it (Playwright does this); a pipe-only launch opens no TCP port and writes no `DevToolsActivePort`; headful works; Chromium exits when the pipe closes. (research-cdp Q1)
- Consequence: nothing else in the pod or cluster can speak CDP to the browser, and a dead daemon takes the browser down with it instead of leaving it uncontrolled. FACT: with a loopback TCP port every process in the container can reach CDP (probe E).
- FACT: no widely used Rust crate supports the pipe (chromiumoxide, headless_chrome are WebSocket only); agent-browser uses no CDP crate, its own client with mostly untyped JSON and about 50 hand-written structs; a 530-line Rust pipe transport exists as precedent (research-cdp Q2).
- DECISION: our own transport and hand-written types for the roughly 40 commands and events we use. No CDP crate. Unknown fields are ignored on decode, so a newer Chromium does not break parsing (FACT: chromiumoxide's closed enums fail on protocol additions).
- Transport design: one reader task splits the stream on NUL and routes responses by id to waiting callers and events by sessionId to per-tab state; one writer task. A fake transport with scripted responses backs unit tests.
- RISK (unverified): whether another process of the same uid could reach the pipe fds. Mitigation in the image: nothing else runs under the browser's uid.

## B2. Browser and tab state kept from events

- DECISION: the daemon keeps, per tab, a model updated only by CDP events, so checks cost no round trip: the frame tree with each frame's current document id (loaderId), sessions of out-of-process frames (auto-attach), requests in flight, open JavaScript dialog, pending file chooser, downloads, child tabs with their opener.
- FACT: agent-browser calls `Page.getFrameTree` on every ref use to compare loaderId (research-cdp Q3). Ours compares against the model.
- Tab budget 8 (FACT: ego harness uses a page budget of 8, review §1). Opening a ninth fails with `tab_limit`.
- Tabs opened by the page (popups, payment windows) are attached automatically and appear in the next result's `[events]` line and in the header.

## B3. Snapshot pipeline

1. For each frame of the tab: `Accessibility.getFullAXTree` (on the parent session with frameId, or on the frame's own session when it is out of process). FACT: this is what agent-browser does; CDP accessibility nodes carry no geometry (research-cdp Q3, Q4).
2. Geometry for `viewport` mode and for the `[below]` counts: one `DOMSnapshot.captureSnapshot` with DOM rects per session, joined to accessibility nodes by backendNodeId; out-of-process frames add the frame's offset. FACT: this is the fewest-calls way; its cost is unmeasured (research-cdp Q4). Fallback if it proves slow on large pages: one injected pass with `getBoundingClientRect`.
3. Render to text in one pass into one buffer.
- Cache: the captured tree of a tab is kept with a change stamp (document ids + a DOM mutation counter + scroll position for the viewport slice). `find`, `extract`, continuation of a cut result, and a snapshot right after an act that changed nothing reuse it. The mutation counter comes from a small observer script installed in an isolated world on every new document.
- TARGET (to be measured in phase 1 on the fixture site and the probe's five sites): viewport snapshot under 100 ms on ordinary pages and under 500 ms on a 12,000-element page, daemon-side. Reference FACTs: `getFullAXTree` took 11–48 ms on ordinary pages and 193 ms (6.2 MB of JSON) on ko.wikipedia inside ego's Chromium; agent-browser's whole `snapshot -i` on a small form took 6.2 ms in the container; its 467 KB ko.wikipedia snapshot took about 300–400 ms after subtracting `podman exec` overhead (probe B, ego section).
- Efficiency rules for the renderer: decode straight into slim structs that skip unused fields; no intermediate untyped JSON tree for the large responses; names collapsed for whitespace and cut at 200 characters; a text child that only repeats its parent's name is dropped; nameless generic containers are dropped and children lifted.
- Token discipline: the default result is the viewport, 20,000 characters at most. Reference FACT: HN whole-page default was 27 KB = 7,609 tokens; ko.wikipedia whole page about 117k tokens by estimate (probe C).

## B4. Refs

- A ref `eN` maps to: tab, frame, document id, backendNodeId, and the role and name seen when it was issued. Numbers only grow within a browser session and are never reused.
- Valid while the document is current. Checked against the tab model, no round trip.
- Rebinding inside a batch only: if the node is gone but the document is the same, and exactly one element in that frame has the same name and a compatible role, the step proceeds on it and reports the rebind. FACT: Playwright binds refs to the element and requires it to be connected; agent-browser binds to backendNodeId and has a same-role-and-name fallback that did not fire when the role changed (research-cdp Q3, probe C).
- All refs die when a person had control, when Chromium restarted, or when the tab closed.

## B5. Action pipeline

- Click: check the ref; `DOM.scrollIntoViewIfNeeded`; `DOM.getContentQuads`; pick a point inside the largest visible quad; hit-test with `DOM.getNodeForLocation` (target, descendant or its label must be hit); `Input.dispatchMouseEvent` moved, pressed, released. FACT: this is the sequence of both mature drivers; an open JavaScript dialog blocks the input acknowledgement, so each mouse command is raced against `Page.javascriptDialogOpening` (research-cdp Q5).
- Text: `fill` focuses the field, selects its content and sends the whole value with `Input.insertText`; `type` sends key events for plain ASCII and `Input.insertText` for everything else, Korean included. FACT: both mature drivers do exactly this and none uses IME composition calls. RISK (unverified): `insertText` may not fire composition events, so a page that depends on them for Hangul could misbehave. Test item for phase 1: Naver and Kakao search and login fields, plus a fixture page that listens for composition events. Fallback if it fails: a composition path with `Input.imeSetComposition`.
- `select` sets the option on native selects through the page and fires the change events; custom dropdowns are clicked like anything else. Native select popups are separate windows and do not need to be opened.
- Dialogs: `Page.javascriptDialogOpening` is recorded; the batch stops with `dialog_open` unless the next step is a `dialog` step; `Page.handleJavaScriptDialog` answers it.
- File chooser: intercepted (`Page.setInterceptFileChooserDialog`) so no native chooser opens; reported as an event. Uploading comes with the file-transfer phase.
- Downloads: `Browser.setDownloadBehavior` with events, into `/data/downloads`; reported as an event; guarded category `file_transfer`.
- Popups and new tabs: `Target.attachedToTarget` with the opener id.
- Stop: between steps only. A step that has sent its input is allowed to finish its receipt.

## B6. Knowing an action started a navigation (the wait fix)

- FACT: the early return measured in the probe comes from polling `location.href` every 100 ms and returning on the first match, which the starting page satisfied (research-cdp Q6).
- DECISION, per action: open a barrier before the action; perform it; make one more round trip on the same session so events already flushed by the renderer have arrived; if a `Page.frameRequestedNavigation` (current tab) or `Page.frameStartedNavigating` was seen for the tab's frames in that window, hold until `Page.frameNavigated` or `Page.navigatedWithinDocument` for that frame, or the navigation failed or was cancelled. FACT: this is Playwright's protection; mouse command responses arrive on the renderer's input acknowledgement and the renderer flushes `frameRequestedNavigation` when it is emitted (research-cdp Q6).
- Then settle: load event or its timeout, then quiet (no requests in flight other than ones older than 5 s such as streams and long polls, and no DOM mutations) for 500 ms; without a navigation, quiet for 300 ms with a 3 s bound.
- RISK: a navigation started later by a timer or after a fetch falls outside the barrier (FACT, same source). Covered by the quiet period in the common case and by `until` when the model knows what it is waiting for; the step line says which of the two happened ("settled", "navigation").
- Conditions (`until`, `wait`) are evaluated only on a document that became current after the action when a navigation was seen.

## B7. Performance and efficiency summary (one table in the document)

Columns: where time or tokens go; what we do; evidence or target.
- Model turns: one `act` runs up to 20 steps, waits, and returns the next observation; errors carry the next move. Evidence: ego 26.5 against 44–51 turns (vendor); five actions and a snapshot in one ego script in 152 ms (n=1).
- Tokens per observation: viewport default with a cap; `find` and `extract` for the rest; secrets hidden; duplicated text dropped. Evidence: probe C sizes.
- Per-call overhead: a long-lived daemon already attached over the pipe; the CLI is a thin client over a Unix socket. Evidence: ego pays about 106 ms per invocation to start its script runtime; agent-browser's MCP path costs 21 ms a call because it spawns its CLI per call (probe B). TARGET: under 5 ms of overhead per CLI call.
- State checks: answered from the event-fed model, no round trips.
- Snapshot cost: slim decoding, one buffer, cache keyed by change stamp.
- Waiting: event-driven with bounded quiet windows; no fixed sleeps.
- Memory: one Chromium per pod, tab budget 8; daemon TARGET under 30 MB resident when idle. Evidence: the probe image idled at about 220 MB in total.
- Trace: JPEG, downscaled, written off the request path.

## B8. Repository layout

```
budeul-browser/
  Cargo.toml                 workspace; toolchain pinned like the sibling repos (1.100.1), edition 2024
  crates/
    nb-api/                  request, response and error types; tool schemas and descriptions
    nb-cdp/                  pipe transport, hand-written protocol types, fake transport for tests
    nb-driver/               tab model, snapshot, refs, actions, waits, find, extract
    nb-daemon/               binary budeul-browserd: supervisor, HTTP API, control state, approvals, trace, live relay, MCP over HTTP
    nb-cli/                  binary budeul-browser: CLI and MCP over stdio
    nb-fixture/              binary for tests only: serves the fixture site on two origins
    nb-e2e/                  end-to-end tests that drive a real container from the host
  image/                     Containerfile, entry script, Chromium policy file
  deploy/                    example Kubernetes manifests for one browser pod
  fixtures/                  the test site
  qa/                        task set and runner notes for model-driven QA
  docs/                      design.md, implementation-plan.md
```
- No C dependencies in v1 (no TLS: the daemon serves plain HTTP inside the pod network and makes no outbound requests itself). Reason: static musl binaries cross-compiled from the developer's Mac with the bundled linker, for linux/arm64 (development) and linux/amd64 (FACT: production nodes and published images are amd64 only; facts-devops §1, §9). FACT: the local podman machine has about 4.5 GB of free disk, too little for a Rust toolchain and build cache in a container (environment check, 2026-12-03).
- The agent-navigator adapter will depend on `nb-api` only.

## B9. Tests and QA

- Unit tests, native on the Mac: renderer (accessibility tree and rects in, text out, from recorded captures), ref table, navigation barrier and settle logic against the fake transport, call journal, approval binding, guard classification, control state machine, live-view input filter.
- End-to-end tests: the host harness starts the image with the freshly built binaries, the fixture server runs inside the container, and the tests call the daemon's HTTP API and assert on the structured results. Fixture pages: plain form (text, radio, checkbox, select, Korean input, a composition-event listener), same-origin and cross-origin iframes, open and closed shadow roots, single-page navigation, slow navigation after a click, navigation that starts from a timer, popup window, the three JavaScript dialogs, element replaced in place, a 12,000-element page, a cookie banner covering a button, password and one-time-code fields, a fake checkout with a pay button, a download link.
- Model-driven QA: Claude Code with Haiku 5.5 through the MCP server; task set = the probe's five public tasks, fixture tasks (multi-step form, find something far down a long page, popup flow, blocked payment that needs approval, help request), with agent-browser on the public tasks as the baseline. Recorded per task: success, model turns, tool calls, tokens of tool results, wall time. A final run with a GPT-6 model once at the end.
- No load tests locally.
