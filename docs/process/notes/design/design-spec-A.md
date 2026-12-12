# Design spec, part A (decisions by the main session; the writer turns this into the Korean design document)

Status of every statement: a line starting with FACT is verified (source given); DECISION is the main session's design choice; OPEN is a question for the owner; TARGET is a goal not yet measured. The document must keep these apart.

## A0. Frame

- Product goal (owner, 2026-12-03): every Agent Navigator agent instance has its own execution environment (their example: a stateful pod). Inside it the agent drives a web browser the way a person does, fast: stay signed in to Naver, Kakao, Instagram; click payment buttons. Computer use on the same display comes later.
- Confirmed decisions (owner, 2026-12-03): B1 a browser container per agent instance; B2 our own Rust CDP driver (agent-browser only as a comparison baseline); B3 our own image (Debian + distro Chromium); B4 typed verbs + `act` batches with condition-based waits, a sandboxed script mode in a later phase; B5 the model sees text only; B7 one profile per (instance, signed-in person), exposed as the Toolset's account owner; B8 a separate `budeul-browser` repository for daemon, image and in-pod CLI, with `BrowserToolset` and the app gate in agent-navigator; B9 the user's own browser is out of scope; B10 the browser tools are a StoneTread Toolset and argument/page checks happen in the Runtime app gate.
- Constraint (owner, 2026-12-03): StoneTread is not finished, so the design must not depend on it. DECISION: budeul-browser is a complete product on its own (daemon + image + CLI + MCP endpoint), built and verified with no StoneTread and no Agent Navigator server. Everything StoneTread- or server-specific is a thin adapter listed in one table with the StoneTread feature it needs, that feature's status today, and the fallback.
- QA rule (owner, 2026-12-03): routine model-driven QA uses Claude Code with Haiku 5.5 as the model that drives the tools; OpenAI GPT-6 models only for the final verification because they cost API money.
- Non-goals: CAPTCHA solving (never); hiding automation signals (default: not done, see open decisions); the model receiving screenshots (needs multimodal messages in StoneTread, which do not exist); credential vault; load testing on a developer machine.
- Speed means model turns first, tokens second, milliseconds third. FACT: ego's own benchmark win is 26.5 turns against 44–51 (review §2, vendor figure). FACT: one agent-browser command costs 1.7–16.6 ms in the container (probe B). So the design spends its effort on: one call that acts, waits and returns the next observation; small observations; errors that say what to do next.

## A1. Components and where they live

```
 person's browser                       cluster
┌────────────────────┐   HTTPS/WSS   ┌──────────────────────────────────────────────┐
│ agent-navigator-web│──────────────▶│ agent-navigator server (api)                 │
│  thread, approvals │               │  browser gateway module:                     │
│  live view panel   │               │   routes instance -> pod, mints view tokens, │
└────────────────────┘               │   relays live view, calls preflight          │
                                     │  (later) StoneTread Runtime + BrowserToolset │
                                     └───────────────┬──────────────────────────────┘
                                                     │ HTTP + WebSocket, per-pod token
                                     ┌───────────────▼──────────────────────────────┐
                                     │ browser pod, one per agent instance          │
                                     │  budeul-browserd (Rust)  ── the only CDP     │
                                     │    │  pipe (fd 3/4)         client           │
                                     │    ▼                                         │
                                     │  Chromium, headful, on a virtual X display   │
                                     │  profile on a volume: /data/profile          │
                                     │  budeul-browser CLI (Unix socket)            │
                                     └──────────────────────────────────────────────┘
```

- `budeul-browser` repository (new): Rust workspace with the CDP transport, the page driver (snapshot, refs, actions, waits), the daemon `budeul-browserd`, the CLI `budeul-browser`, the container image, Kubernetes manifests for one browser pod, a fixture site for tests, and the QA task set.
- `agent-navigator` (server): a browser gateway module and, when the server moves onto StoneTread, the `BrowserToolset` adapter and the app gate rules.
- `agent-navigator-web`: a live view panel, extra facts on the approval card, a browser status card.
- `budeul-devops`: manifests and cluster changes for browser pods.
- DECISION: one container in the pod. The daemon is PID 1's child (under a small init) and starts the X server, the window manager and Chromium itself, because the DevTools pipe only exists between Chromium and the process that launched it. The daemon restarts Chromium if it dies and closes it cleanly on SIGTERM.

## A2. Model-facing tools (v1: five tools)

DECISION: five tools, not thirty. FACT: agent-browser's MCP `core` profile is 33 tools and 29 KB of schemas (probe B). Tab handling, dialogs, navigation and waiting are steps or headers inside these five.

Names as the model sees them through StoneTread: `browser__snapshot`, `browser__act`, `browser__find`, `browser__extract`, `browser__request_help` (toolset name `browser`; FACT: StoneTread forms `{toolset}__{tool}`, max 64 chars, facts-stonetread §1).

Every tool result is plain text written for the model (FACT: `ToolsetOutput.content` is a String). The daemon also returns the same result as structured JSON for programs and tests; the adapter passes only the text on.

### snapshot
Arguments: `tab` (optional, default the active tab), `mode` = `viewport` (default) | `full` | `interactive`, `max_chars` (default 20,000, max 60,000), `snapshot_id` + `offset` (to continue a result that was cut: the daemon keeps the text of the last few snapshots, so a continuation reads the same capture and not a new one).
Result shape (illustrative, the exact grammar is fixed in the implementation and documented there):
```
[browser] tab t2 of 3 · https://search.naver.com/search.naver?query=... · "한강 공원 : 네이버 검색"
[view] 0-800 of 9,420 px · snapshot s41 · control: agent
- banner
  - searchbox "검색어를 입력해 주세요." [ref=e12] value="한강 공원"
  - button "검색" [ref=e13]
- main
  - heading "한강공원" [level=2]
  - link "한강공원 - 나무위키" [ref=e31]
[below] 8,620 px more: 14 headings, 212 links, 3 forms
[cut] showed 20,000 of 31,412 chars; continue with snapshot_id s41 offset 20000
```
Rules:
- Built from the accessibility tree of every frame of the tab, cross-origin frames and shadow roots included, inlined where they sit in the page. FACT: both agent-browser on stock Chromium and ego do this (probe C and ego section).
- `viewport` keeps nodes that intersect the viewport plus their ancestors, then one `[below]`/`[above]` line that counts what was left out. FACT: ko.wikipedia full snapshot 949 KB against 22 KB for the viewport (probe, ego section); agent-browser has no viewport mode and no marker (probe C).
- `interactive` keeps only elements a person can act on, with the nearest heading or landmark as context.
- One line per node: role, accessible name in quotes, `[ref=eN]` only on nodes that can be acted on or scoped, then states (`checked`, `disabled`, `expanded`, `value=`). Generic containers with no name are dropped and their children lifted. Unnamed controls get a hint from what is readable around them (FACT: agent-browser does this with `hint=`; 61 HN lines had nothing at all, probe C).
- Values of secret fields are never printed: `input type=password`, and fields whose autocomplete says one-time code or card number/security code. The line shows `value=<hidden>`. Reason: tool results are stored as events and messages (FACT: StoneTread events are database rows, facts-stonetread §7).
- The header always lists the active tab, the number of tabs, the scroll position, the snapshot id, the control state, and any open JavaScript dialog or pending file chooser.
- Page text is data, never instructions; the tool description says so, and no part of the result is formatted as if the tool itself were speaking except the bracketed header lines.

### act
Arguments: `tab` (optional); `steps` (1 to 20), each `{ "do": ..., ... }`; `until` (optional extra condition: `{text}`, `{url}` glob, `{gone: ref}`); `observe` = `viewport` (default) | `interactive` | `none`; `max_chars`; `approval` (a token, only for a step that needs one).
Steps: `goto {url}`, `click {ref}`, `fill {ref, text}` (replace the field's content), `type {text}` (into the focused element), `press {key}`, `select {ref, option}`, `check {ref, checked}`, `hover {ref}`, `scroll {to: top|bottom|ref, ref?, by?}`, `back`, `forward`, `reload`, `wait {text | gone | ms}`, `tab {op: new|focus|close, id?, url?}`, `dialog {op: accept|dismiss, text?}`. `upload` and `download` handling are specified but ship in a later phase.
Result: one line per step, then events, then the next observation:
```
[act] 3 of 3 steps ok · 1,240 ms
1 fill e12 ok
2 press Enter ok -> navigation, new document https://search.naver.com/...
3 settled after 620 ms
[events] popup: tab t3 "결제" https://pay.naver.com/...
[browser] tab t2 of 3 · ...            (the snapshot, same grammar as above)
```
When a step fails the batch stops there; later steps are listed as not run; the observation shows the page as it is now:
```
[act] stopped at step 2 of 4 · steps 3-4 not run
1 fill e12 ok
2 click e99 failed: stale_ref. e99 belongs to a document that is gone; use the refs below.
```
FACT: agent-browser's batch continues past a failure unless `--bail` and omits the rows after it without saying so (probe B).
Rules for one step:
1. Resolve the ref. A ref is bound to (tab, frame, document, DOM node) plus the role and name it had. If the document is gone the step fails with `stale_ref`. If only the node is gone and exactly one element with the same name and a compatible role exists in the same frame, the daemon rebinds and says so in the step line (`rebound e810 -> e915`); with zero or several candidates it fails. FACT: Wikipedia swaps its searchbox for a combobox of the same name on input and agent-browser's ref then failed (probe C).
2. Scroll it into view, find where to click, and hit-test: the element that would receive the click must be the target, a descendant, or its label. Otherwise fail with `obscured` and name what is on top (cookie banner, modal).
3. Send real input events through CDP at browser level, not synthetic DOM events.
4. Collect a receipt: navigation started (and in which frame), new tab or popup, JavaScript dialog, download, file chooser, focus or value change.
Waiting (B4, condition-based):
- After every step that produced a receipt of navigation, the next step and the final observation wait for the new document: commit, then load-or-timeout, then quiet (no network requests in flight except long-lived ones, no DOM mutations) for 500 ms, bounded. A wait is never evaluated against the document that was current before the action when a navigation was requested by it. FACT: a URL-pattern wait returned against the starting page because the pattern also matched it, and the snapshot then failed (probe B, D).
- After steps with no navigation: quiet for 300 ms, bounded at 3 s, so client-side rendering settles.
- `until` and `wait` steps add an explicit condition on top; they time out with an error that says what was seen instead.
- Limits: a step 10 s by default, a batch 30 s by default and 120 s at most.
Idempotency: every call carries a `call_id` from the caller. The daemon journals the result of each `call_id` for 24 h and answers a repeated `call_id` from the journal without acting again. This is what lets the adapter declare `act` idempotent to StoneTread (FACT: an `unknown` outcome of an idempotent tool is retried once automatically; `cx.tool_call_id()` is available; facts-stonetread §6, §1).

### find
Arguments: `tab`, `text` and/or `role`, `limit` (default 20). Searches the whole page (all frames), not just the viewport. Result: matching nodes with refs, their nearest heading or landmark, and where they are relative to the viewport. Purpose: reach what the viewport snapshot left out without paging through it. FACT: the answer lay beyond a 12,000-character cap in three of five scripted tasks (probe D).

### extract
Arguments: `tab`, `ref` (scope; default the main content), `what` = `text` | `links` | `table` | `form`, `max_chars`, `offset`. Returns readable content with paging. `form` lists fields with current values, secret values hidden. Purpose: reading an article or a table is not navigation and should not cost a snapshot of the whole tree.

### request_help
Arguments: `reason` = `sign_in` | `two_factor` | `captcha` | `payment_auth` | `other`; `message` (what the person should do). Effect: control state goes to "help requested"; the owner is notified; when the person hands the browser back the result says who, when, and their note, and tells the model to take a new snapshot. If nobody takes over within the limit (default 10 min in standalone use) the result says so.

### Error codes (stable, part of the contract)
`stale_ref`, `unknown_ref`, `not_found`, `not_visible`, `obscured`, `disabled`, `not_editable`, `timeout`, `navigation_failed`, `blocked_url`, `dialog_open`, `tab_limit`, `approval_required`, `page_changed`, `secret_field`, `human_in_control`, `paused`, `cancelled`, `browser_restarted`, `internal`. Every error line ends with one sentence that says what to do next. FACT: agent-browser attaches a `code` to only some errors (probe B).

## A3. Daemon interfaces

- HTTP/1.1 + JSON. `POST /v1/tools/{snapshot|act|find|extract|request_help}` take the tool arguments plus an envelope (`call_id`, caller label) and return `{ok, text, data, error}`.
- Control plane: `GET /v1/state`; `POST /v1/control/{take|release|pause|resume}`; `GET /v1/live` (WebSocket, live view); `POST /v1/preflight` (page facts for a planned `act`, see A5); `POST /v1/approvals` (issue an approval token); `GET /v1/events` (server-sent events: help requested, control changed, approval needed, browser restarted); `GET /v1/trace/{call_id}`; `GET /v1/screenshot`; `POST /v1/cancel`; `GET /healthz`; `GET /v1/info`.
- Two scopes. Agent scope may call the five tools and nothing else. Control scope may do everything. DECISION: whatever holds only the agent scope can never approve its own action, take control, watch the live view, or read traces. Inside the pod the agent scope is a Unix socket; the control scope is a second socket and a TCP port that requires a per-pod bearer token and is reachable only from the server (NetworkPolicy).
- CLI `budeul-browser`: one subcommand per tool and per control call, `--json` for the structured form, steps as JSON on stdin or as arguments. It is the same binary the tests and the QA sessions use.
- MCP: the same five tools over stdio (`budeul-browser mcp`) and over Streamable HTTP on the daemon. Purpose: any MCP-capable harness can drive the browser today, Claude Code for QA first. FACT: StoneTread already has an `McpToolset` (Streamable HTTP, behind a feature that is off by default; it cuts text at 64 KiB and drops pictures; facts-stonetread §8), so MCP is also a possible first connection to StoneTread before a native adapter exists.

## A4. Who is in control (state machine)

```
                 request_help                  take
      AGENT ────────────────────▶ HELP_REQUESTED ────────▶ HUMAN
        ▲  ◀─── withdrawn / no one came ───┘                 │
        │                     take (a person interrupts)     │
        │◀───────────────────────────────────────────────────┘
        │        release (hand back) or idle for 10 min
      PAUSED: a person froze the agent without taking the keyboard; resume returns to AGENT
```
- AGENT: tools work; people watching see the screen but their input is discarded by the daemon.
- HELP_REQUESTED: the agent asked; tools other than `snapshot` are refused; waiting for a person.
- HUMAN: exactly one person holds input. Agent tools are refused at once with `human_in_control` (they do not queue, and `snapshot` is refused too, so a one-time code typed by the person cannot reach the model). A batch that was running stops after its current step. No trace screenshots are taken.
- Leaving HUMAN or PAUSED invalidates every ref; the next agent result starts with a line saying a person had control from when to when.
- Who may take control: the instance's owner by default (FACT: instances have `ownerId`; StoneTread's default for answering is the account owner; facts-server-web §2, facts-stonetread §4). The server authenticates the person and mints a short-lived token with role `viewer` or `controller`; the daemon verifies it and enforces the role itself.

## A5. Approvals

- DECISION: the daemon supplies page facts; policy is decided outside it (the app gate in StoneTread, a policy file in standalone use); the daemon then enforces the decision at the moment of acting.
- Guarded categories in v1: `payment` (a click or submit that completes a payment or order), `publish` (sends content to other people: post, comment, message, mail), `destructive` (delete, cancel, unsubscribe), `account_change` (account or security settings), `file_transfer` (upload, download). `secret_field` is not approvable in v1: the agent may not type into password, one-time-code or card fields at all; a person does that through the live view. Browser permission prompts are denied by browser policy.
- Classification is best effort (button and form text in Korean and English, form fields, known payment origins). It will miss cases. The hard rules that do not depend on classification: the secret-field rule, and a per-origin strict list (payment providers and banks) on which every click that can submit needs approval.
- Flow without StoneTread: an `act` whose step is guarded and carries no token stops at that step with `approval_required`, the facts (origin, page title, the target's role, name and text, category) and an approval id. A control-scope caller approves; the token goes into a second `act`. Used as is by QA sessions and by the CLI.
- Flow with StoneTread (FACT for every StoneTread behaviour: facts-stonetread §3, §4): the app gate receives the call with its arguments, calls `preflight`, and returns `Approval` with a message built from the facts and a remember key `browser/<category>/<origin>`; the run ends as an interrupt; the person answers; a continuation run on any worker executes the stored arguments; the adapter then asks the daemon for a token and calls `act`.
- Binding: an approval is bound to the call id, the step, the page origin and URL, and the target's fingerprint (role, name, text, document). At execution the daemon compares; if the page or target differs it fails with `page_changed` and nothing is clicked. Reason: FACT StoneTread's re-check before an approved call compares tool, schema, account and gates, not the page.
- What the person sees: FACT a StoneTread approval carries only a message string plus the tool name and arguments; FACT the web card shows a title, a detail string and a payment block (facts-server-web §8). DECISION: the message carries the facts in words; the web additionally asks the gateway for a preview of the pending step (screenshot with the target outlined, origin, amount if readable) by tool call id. The preview is an extra; the text alone must be enough to decide.

## A6. Trace

- For every `act`: a JSON line (time, call id, steps, results, URL before and after, snapshot ids, durations) and a before/after screenshot (JPEG, downscaled), on the pod's volume under a size and age limit (1 GB or 7 days). Fetched through the gateway on demand.
- Nothing of this travels as AG-UI events (FACT: events are database rows and are dropped above 10,000 unwritten per run; facts-stonetread §7). At most a small activity event: call id, URL, title.
- While a person is in control nothing is recorded except the interval.

## A7. What depends on StoneTread, and what happens without it

One table in the document. Columns: what the browser tool needs; the StoneTread feature; status at HEAD 610235f (2026-12-03) from facts-stonetread §10; fallback. Rows:
1. Register tools: `Toolset` trait (`list_tools`, `call`). Implemented and tested. Fallback: MCP endpoint through `McpToolset`, or no StoneTread at all (CLI, MCP).
2. Classify by arguments and page: Runtime app gate, async, sees arguments. Implemented and tested. A failing gate denies (`PERMISSION_NOT_CHECKED`). Fallback: the daemon's own guard (A5), which is always on.
3. Approval, answer, continuation run on any worker: implemented and tested. Fallback: daemon approval tokens through the gateway.
4. Remembered approvals: grants with key, account, requester, scope, expiry. Implemented and tested. Fallback: none in v1 (every guarded step asks).
5. Hand-off to a person: gate decision `Input` before the call (implemented and tested). A blocking interrupt raised from inside a running call does not exist. DECISION: `request_help` is modelled as an `Input` question; the tool body only records the hand-back. Never rely on interrupting from inside `call`.
6. Unknown outcome: `idempotent` tools are retried once. Implemented and tested. Needs the daemon's call journal (A2).
7. Stop: cancellation token, 2 s grace. Implemented and tested. The adapter calls `cancel`; the daemon stops between steps.
8. Time limit: `tool_timeout` has no default. The adapter sets its own limit above the batch maximum.
9. Result size: 128 KiB default cap, cut blindly. The adapter keeps results under it (20,000 characters of Korean text is about 60 KB).
10. Status to the UI: `cx.emit(ToolEvent::Activity)` becomes `ACTIVITY_SNAPSHOT`. Implemented and tested. Small content only.
11. Screenshots to the model: not possible, messages are text only and image parts are dropped. Not planned in StoneTread docs. Consequence: B5 stands; computer use waits for this.
12. Files and traces: no blob or artifact store. They stay in budeul-browser.
13. Identity: `Toolset::account()` and `account_owner()`. Implemented and tested. The adapter sets the profile label and the instance owner.
Also state plainly: FACT the Agent Navigator server is a fixture-driven mock that does not depend on StoneTread, has no authentication of its own (HTTP Basic at Caddy), no database and no WebSocket (facts-server-web §1, §5); FACT the web has no iframe, video, canvas or WebSocket today (facts-server-web §9). So the adapter cannot be exercised end to end until the server runs on StoneTread; until then the product path is demonstrated with the gateway, the live view panel and scripted scenarios.

## A8. Phases and how each is verified

Phase 0, repository and skeleton: the `budeul-browser` repository, the image for amd64 and arm64, the daemon starting Chromium over the pipe, health check. Done when the container starts and `budeul-browser snapshot` prints a page.
Phase 1, driver: snapshot (three modes), refs, act with waits and receipts, find, extract, tabs, error codes, CLI, MCP. Verified by (a) Rust integration tests against a local fixture site (forms, same- and cross-origin iframes, shadow roots, single-page navigation, popup, dialog, slow load, element replaced in place, very long page, Korean text input); (b) Claude Code with Haiku 5.5 driving the tools over a fixed task set (the probe's five tasks plus form and multi-page tasks), recording turns, tool calls, tokens, time and success, with agent-browser on the same tasks as the baseline; (c) one final run with a GPT-6 model.
Phase 2, people in the loop: live view, control state machine, request_help, guard and approval tokens, trace. Verified with the fixture site and by the owner signing in to Naver, Kakao and Instagram by hand through the live view, then restarting and recreating the container and checking the session is still there.
Phase 3, product integration: gateway module in the server, live view panel and approval extras in the web, manifests and cluster changes in budeul-devops, capacity measured on an amd64 node.
Phase 4, StoneTread adapter: `BrowserToolset` and app gate rules, when the server runs on StoneTread.
Later: script mode (`browser__run`), delta observations, pods that sleep when idle and a controller that creates them per instance, computer use (needs image input in StoneTread), credential vault.
Phases 0 to 2 need nothing from StoneTread or the server.
No load test on a developer machine; capacity numbers come from phase 3 on the real node type.
