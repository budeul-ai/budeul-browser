# R2 fix round: rulings and owners

Coordinator, 2026-12-04. The four cold reviews are in `r2-findings-{control,live,guard,wiring}.md`
(numbers below are theirs). Rulings for control, live and wiring are in `coordinator-state.md`
(entries of 11:1x); this file adds the guard rulings and says who changes what. Where this file
and a finding's own "fix" line differ, this file wins. Everything not listed as "limit" is fixed.

## Owners (files; nobody edits outside their own)

| owner | files |
|---|---|
| G, guard fixer | `crates/nb-guard/**`; once, at the start, the mechanical `..Default::default()` at the literals in `crates/nb-daemon/src/rules.rs` so new fields do not break the build |
| L, live fixer | `crates/nb-live/**`; in nb-daemon `http/access.rs`, `http/serve.rs`, `http/people.rs`, `display.rs`, and the gate that nb-live calls (the `InputGate` impl in `control.rs`, that part only); `image/chromium-policy.json` |
| D, control builder | `crates/nb-driver/**`, `crates/nb-api/**`, the rest of nb-daemon (`control.rs` outside the gate impl, `http/help.rs`, `act.rs`, `calls.rs`, `rules.rs`, `trace.rs`, journal, `config.rs`) |
| harness | `crates/nb-cli`, `crates/nb-e2e`, `tests/`, `fixtures/` (D and G may add pages under `fixtures/real/` and `fixtures/r2/`), `image/openbox.xml`, `image/Containerfile`, `dev/` |
| QA owner | `qa/`, `docs/process/notes/m3/real-sites.md` |

Order: G first adds its new fact types (ten minutes of work) and writes their meaning at the
top of `docs/process/notes/review-2/r2-fix-guard.md`; D starts with the control and wiring items and fills the
new facts when that note exists. D touches `control.rs` and `help.rs` last and reads L's notes
(`docs/process/notes/review-2/r2-fix-live.md`) first. Each owner uses its own `CARGO_TARGET_DIR`.

## Guard rulings

| # | ruling | owner |
|---|---|---|
| 1 | The focused element is named as refs are named (accessibility tree), so a control named by `value`, `alt` or `aria-label` gets a click's verdict from the keyboard too. `click` falls back to the form's submit text when the target is the form's submitter. | D (name), G (fallback) |
| 2 | An approval covers what is sent. The fingerprint takes a hash of the non-secret values of the target's form or implied form, and the count of filled secret fields; the facts a person sees list those values (cut to 200 characters each, 30 fields at most, secrets as `<hidden>`). Preflight gives no approval id for a guarded step that comes after a fill, select, check or type of the same call: its answer says the approval is asked when the act reaches the step. The way without preflight stays: `act` stops with `approval_required`, the values are on the page by then and in the facts, the agent repeats the guarded step with the token; a changed value is `page_changed`. | G (hash, facts), D (values from the page, preflight) |
| 3 | The confirm-in-context rule reads the modal's question (its body text and `aria-describedby`), with the title after it. | D (text), G (rule) |
| 4 | A veto word cancels a rule only where it negates the act (next to the verb: "결제 취소", "삭제 안 함"), not anywhere in the text. Add the verbs for subscribing, topping up and booking. Extend the table with the reviewer's examples and report precision and recall again. | G |
| 5 | Send, transfer and remit words on a page about money are payment, not publish. | G |
| 6 | Ctrl+Enter and Cmd+Enter in a field that takes text are judged as the send button of that field (`submit_text`). Other page shortcuts: limit, written down; strict origins cover them there. | D (facts), G (rule) |
| 7 | A dialog's approval is bound to the step that opened it: its target's node, name and context go into the facts and the fingerprint, and are shown. | D (facts), G (fingerprint) |
| 8 | The guard judges the element whose activation runs: the closest activatable ancestor of the point that will be pressed (button, link, submitter, summary, label's control). `download()` uses the closest link. | D |
| 9 | The strict rule looks at every frame from the target's up to the top page, at the frame a dialog came from, and at the opener of an `about:blank` or `blob:` document. | D (origins), G (rule) |
| 10 | `reload` of a document that was loaded by POST is refused: the error says the page came from a submitted form and to open the address with `goto` instead. No approval path. | D |
| 11 | `check`, `uncheck` and `select` are judged by label and context with the rules a switch gets. | G |
| 12 | Enter in a field: judged by the default button's text and by the form's action address. | G |
| 13 | The target is looked at again right before the input event: the hit at the point is still inside the judged element, and for keys the focus is still the judged element; else the step fails `page_changed` without sending input. | D |
| 14-17 | Fix as written (cuts below the fold limit, Space on a role-less button, more look-alikes, show where the act goes: form action or link address). | G (14-16), D and G (17) |
| 18 | Pending approvals: the facts are frozen when the approval is made; at most 16 new ones a minute per daemon, the oldest unused one goes first at the cap. | G |
| 19 | No `Debug` output can print a token. | G |
| 20 | No guard work on steps that cannot be guarded: classify the action first, cut text before folding, gather the form lazily. Measure a click and the 8-step fill batch before and after. | G, D |
| 21 | Check on Chromium; fix if real. | D |
| 22 | Limit, written down (Enter on the body while a custom modal listens for keys). | notes |

## Also for D, from the QA owner's probe of real pages

`docs/process/notes/m3/real-sites.md` lists more driver problems (A, C, N, J, H, D, I and smaller ones).
They are not part of this round's first pass; the coordinator assigns them when the QA owner
has reported. J ("`fill` reports ok, the page never sees the text") is the one to read now,
because it may share a cause with the input changes of this round.

## What changes for e2e (harness part 3, after the fixers report)

- Live: the token travels in `Sec-WebSocket-Protocol`, not in the query; one connection per
  controller token; caps per token; connections end at expiry; `DELETE /v1/live-tokens/{id}`.
- Chromium policy: no fullscreen, no `file://` and DevTools addresses, no extension install.
- Dialog on mousedown: no `click` after either answer.
- Trace: no pictures of a tab between a hand-back and its next new document, none on strict
  origins; records bounded.
- Control: nothing from the time a person held the browser reaches a result; `type` stops at a
  take; refusals come at once; refused calls are not journaled.
- Guard: the cases of the table above; `reload` after POST refused; values in the facts.
- TCP: the agent scope has its own limit and a busy error.
