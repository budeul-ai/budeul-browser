# R2 fix round, guard side (crates/nb-guard): notes

Builder: guard (G). Plan: `docs/process/notes/review-2/r2-fix-plan.md`; findings: `r2-findings-guard.md`.

## For the control side: the new facts (in the code now, 2026-12-04)

All new facts are optional: a field left at its default means "not known", and every
literal that ends in `..Default::default()` still compiles (done once in
`crates/nb-daemon/src/rules.rs` for `Page`, `Target`, `Form`; nothing else touched there).
`nb_guard` now also exports `FieldValue`, `Value`, `Modifiers`.

### `Page`
- `opener_origin: Option<&str>`: when the page's own origin is opaque or empty
  (`about:blank`, `blob:`, `data:`, `srcdoc`, `null`): the origin of the document that opened
  or created it (`window.opener`, or the creator of the popup). Ruling 9.

### `Target`
- `frames: &[&str]`: the origins of every frame that holds the target, from its own frame out
  to the frame right under the top page; empty for the top document. A frame with an opaque or
  empty origin is listed by the origin of the document that created it. Keep filling
  `frame_origin` (= `frames[0]`) as now. Ruling 9.
- `question: Option<&str>`: for a target inside a modal (`role=dialog|alertdialog`, `<dialog
  open>`, `aria-modal=true`): the question: the text of its `aria-describedby`, else its text
  without its title (heading or `aria-labelledby` text) and without the buttons' text. When it
  is long, cut it **from the start** so that the end next to the buttons stays; up to 1000
  characters. The title goes on in `context`. Ruling 3.
- `option: Option<&str>`: for a `Select` step, the label of the option to be chosen. Ruling 11.
- `multiline: bool`: the focused field takes several lines (`textarea`, contenteditable that
  is not single-line). Send a plain Enter there as `Action::PressEnter` with `multiline:
  true` (the guard now decides; mapping it to `Other` yourself also stays correct). Ruling 6.
- `name`, `text`, `context`: please send them uncut up to 4096 characters, or, when you must
  cut, keep both ends (`head … tail`): Korean puts the verb last. Ruling 14.

### `Form` (the target's form, or the implied form of a field outside any form)
- `action: Option<&str>`: the whole address the form is sent to (resolved `action`, or the
  submitter's `formaction`), query included. `action_origin` stays. Rulings 12 and 17.
- `values: &[FieldValue]`: every field the form sends, in tree order (hidden inputs
  included), as `FieldValue { name, value }`:
  - `name`: the accessible name, else the `name` attribute.
  - `value: Value::Text(&str)`: the current text; for a select the chosen option's label; for
    a checkbox or radio `"on"` when checked, `""` when not.
  - `value: Value::Secret { filled }` for every secret field (password, one-time code,
    `cc-number`, `cc-csc`, the driver's secret list): **never its text**, only whether it
    holds something.
  - Read them in the same round trip as the other facts, right before the guarded step; at
    most 200 fields (the guard binds all it gets and shows 30).
  Ruling 2: the approval binds a hash of the non-secret values and the number of filled
  secrets; the person is shown the values.
- `submit_text`: as now, the default button's text (first submit control in tree order).

### `Action` (new variants; the old ones are unchanged)
- `Action::PressSpace`: every Space of a `press` with the focus on an element. Send it for
  every role (the guard decides: button or element without a role like Enter, box or switch
  like a check, text field nothing). Replaces `space_on` in rules.rs when you get to it.
  Ruling 15.
- `Action::Press { key, modifiers: Modifiers { ctrl, meta, alt, shift } }`: every other key or
  chord of a `press`, **an Enter with any modifier included** (`Control+Enter`,
  `Meta+Enter`, `Shift+Enter`). `key` is the key's name as the step wrote it (`Enter`,
  `Delete`, `e`). Ruling 6. A plain Enter stays `PressEnter`.

### A `dialog` step (ruling 7)
- `target` of a `Dialog` action is now **the element whose step opened the dialog**, when a
  step of this daemon did (its role, name, text, context, node, frames), so the approval is
  bound to it and the person sees it. When nothing known opened it (a dialog during load),
  send a `Target` with empty role and name and only `frames` filled.
- `target.frames` for a dialog: the frames of the document that raised it (CDP
  `Page.javascriptDialogOpening` gives the frame id), not of the opener element if they
  differ.

### `Form.method`, `Form.action`: give them only for a form element
The guard takes "method, action or action_origin present" to mean a real `<form>`. Leave all
three empty for the implied form of a field outside any form (as `FormSite` does now). Two
rules depend on it:
- a box or an option in a form element with a submit control is not judged; the submit is
  (ruling 11);
- Enter in a POST form whose action says pay or order is payment (ruling 12).

### What the person is shown (in `Facts` now)
- `Facts.opener_origin: Option<String>`.
- `FactsTarget`: `frames: Vec<String>` (at most 8 shown, all bound), `question:
  Option<String>` (up to 1000 characters, its end kept), `option: Option<String>`. For a
  dialog, `Facts.target` is the opener you send.
- `FactsForm`: `action: Option<String>`, `values: Vec<FactsValue>`, `values_left_out: usize`.
  `FactsValue { name, value, secret }`. Each value is cut to 200 characters; at most
  `nb_guard::VALUES_SHOWN` (30) are listed, and all of them are bound. A filled secret is
  `nb_guard::HIDDEN` (`<hidden>`) with `secret: true`; an empty one is `""` with
  `secret: true`.
- Addresses (origin, url, href, frames, action, opener) are shown without `user:password@`.
- `Facts::step_facts()` still fills only what `StepFacts` has today. Carry the rest into
  `StepFacts` or `GuardedStep` (nb-api is yours). Ruling 17: the bound facts are the facts
  shown.

### `Guard::waiting(now) -> Vec<Waiting>` for `GET /v1/approvals` (coordinator 11:55)
The approvals that wait, oldest first, at most 256:

```
pub struct Waiting {
    pub approval_id: ApprovalId,
    pub facts: Facts,        // frozen at the first ask; never rewritten while it waits
    pub made_at: Instant,
    pub expires_at: Instant, // made_at + 24 h; after that it is gone
    pub approved: bool,      // a live, unused token exists; approving again replaces it
}
```
- It sweeps first, like the other calls. Turn `Instant` into wall-clock milliseconds the way
  `review.rs::after` does.
- An approval is removed from the list when its token opens the step, or when it is pushed out
  at the cap.
- An ask the rate refused (below) is never listed.
- Present the facts like the other facts: page text, quoted, never at the start of a line.

### Other API changes you will see (nothing of yours breaks; `cargo check -p nb-daemon` passes)
- `ApproveError::Throttled(ApprovalId)` (ruling 18). An ask past 16 new ones a minute still
  stops its step with `approval_required` and an id, but that id is not kept: `pending()` is
  `None`, and `approve` returns this error ("run the step again to ask for it anew").
  `review.rs` sends it to the catch-all (400 `invalid_argument`) today. A 409 or 429 would say
  more; that is your call.
- `Bound::Values` ("values the form sends") and `Bound::Choice` ("option chosen") can appear
  in `PageChanged.changed`.
- `Source::{ModalQuestion, TargetOption, OpenerOrigin}`.
- New rule ids: `strict/opener-origin`, `payment/form-action`, `payment/priced-message`.
- `Facts`, `FactsTarget` and `FactsForm` have more pub fields; read access only, as now.

## Status of the rulings

Proof: "table" means rows in `tests/table.rs` `r2()` (82 rows, each tagged `R2-n`). All 55
rows that the code from before this round gets wrong are R2 rows; they were run against a
copy of that code in the scratchpad. "test" means a named test in `tests/approvals.rs`.

| # | done | how proved |
|---|---|---|
| 1 | `activate()` falls back to `form.submit_text` when the target submits its form and has no words of its own (empty or symbols only). Enter, Space and click all go through it. | table: 3 rows fail before (Enter and Space on a focused nameless submit, an image input); 2 negatives (search form, `type=button`) |
| 2 | Fingerprint `values` = hash of the non-secret (name, value) pairs in order plus the count of filled secrets. A change gives `page_changed` with `Bound::Values`, and nothing is used. Facts list the values. | tests `an_approval_covers_the_values_the_form_sends` (amount changed; PIN emptied; same values still open), `many_and_long_values_are_cut_when_shown` |
| 3 | `in_context` reads `target.question` first, then `context` (the title), then the form name. | table: 3 rows fail before (titles 알림 and 주문 확인, a 330-character body); 1 negative |
| 4 | Payment vetoes now have scope `Verb`: a veto word cancels only where it governs the matched words. In Korean that means after them, in English before them; a veto inside the match never cancels, and one overlapping it always does. Other categories keep `Sentence` scope (`검색어 삭제` stays free). Text is read sentence by sentence; rule order decides before sentence order. New words: 정기·자동결제 신청/등록, 포인트·캐시·머니·코인 충전, 결제를 진행, 예매하기; for orders, 멤버십 시작/가입, 예약하기, Book/Reserve/Upgrade; Complete checkout and booking; Add funds, Recharge; `payment/priced-message` (구독·가입·예약·신청하시겠습니까 with an amount). | table: 24 rows fail before (all of the reviewer's labels and messages, among them "…Place order?", which was destructive); 10 negatives |
| 5 | `payment/send-money` needs `Money`: an amount in the label, the title or the text around the target or its question, or a title or address about a transfer. It comes before publish. | table: 3 rows fail before (the reviewer's toss case among them) |
| 6 | `Press{Enter}` with Ctrl or Meta is judged as Enter in a field, also in a multiline field (submit text, compose). A plain or Shift Enter in a multiline field gives nothing. Other keys: strict only, and not keys that move the focus or edit a field. | table: 5 rows fail before; `#` on a mail list kept as a MISS row (limit) |
| 7 | No guard code was needed. The fingerprint already hashed `site.target` (role, name, context, node) for a dialog, and the facts show it. It works once D sends the opener as the target. | test `a_question_is_bound_to_the_step_that_opened_it` (episode 12 approved, episode 13 gives `page_changed` [Context, Element]); it passes on the old code too, so it pins your side of the contract |
| 9 | The strict rule checks `page.opener_origin` (`strict/opener-origin`), `frame_origin` and every one of `target.frames`, and `form.action` as well as `action_origin`. | table: 4 rows fail before (an issuer frame inside the PG frame, a blank popup the PG wrote, and typing and Tab on a strict page, which step 1 had made strict); Delete on a strict page stays strict |
| 11 | Check, Select and a click on a box or option are judged by name, option, text and question. Only the rules marked `choices` apply (final payment words, destructive, account). This happens when no form element with a submit control waits. A switch is judged as before. A radio is never judged. | table: 5 rows fail before (2단계 인증 사용 by check, click and Space; select option 영구 삭제; 자동결제 신청); 3 negatives (radio 네이버페이 결제, 결제 정보 저장, sort select) |
| 12 | Enter in a field falls back, after submit text, fields and form name, to `payment/form-action`: a POST form whose action address has an order or pay word. The address is split at camel case (`orderPay.do`). | table: 2 rows fail before; GET order search stays free |
| 14 | The fold keeps the first and the last 2048 characters of a longer text, and reads at most the first and last 32 KiB. | table: 1 row fails before (a 5100-character name); unit test `long_texts_keep_their_start_and_their_end` |
| 15 | PressSpace: on a button or an element without a role, like a click. On a box or switch, like check. On a link or field, nothing. Strict only off fields. | table: 2 rows fail before |
| 16 | Small capitals, IPA capitals, raised letters, letterlike symbols (ℙ ℂ ℝ …), and parenthesised and squared letters are folded. Double-struck letters were already folded. | table: 3 rows fail before; unit test in `fold.rs` |
| 17 | Facts show the frames, the form action, the opener, the question and the option, without userinfo. All of them are bound. | test `the_facts_show_where_the_act_goes` (frames, action, opener and question each change → Frame, Form, Origin, Context) |
| 18 | Facts are frozen at the first ask. At most 16 new pending a minute; past that, the step stops and its id is not kept (`Throttled`). At the 256 cap, the oldest pending without a live token goes. | tests `a_flood_of_asks_neither_pushes_out_nor_rewrites_an_open_approval`, `the_facts_of_a_waiting_approval_do_not_change` (both fail on the old store), `waiting_approvals_and_live_tokens_are_bounded` (reworked for the rate) |
| 19 | No guard type printed a token before or now. The leaking types are D's (`ActArgs`, `StepSite`, `ApprovalResponse`, `LiveTokenResponse`). | test `tokens_never_reach_debug_output`, extended to a site with values, `PageChanged`, `Used`, another token, and the facts |
| 20 | `classify` returns at once for `Other`. The page kind (title fold, address split, context amount) is computed only when a matched rule needs it. Text is bounded before folding. | cost numbers below |
| + | `Guard::waiting()` for `GET /v1/approvals` | test `waiting_approvals_are_listed_as_they_were_asked` |

### Precision and recall (`tests/table.rs`, words only, strict rows left out)
- Old table (230 rows) on the old code: precision 104/105, recall 104/107.
- New table (312 rows) on the old code: precision 109/116 (0.940), recall 109/164 (0.665).
- New table on the new code: precision 158/159 (0.994), recall 158/162 (0.975).
  - The one false alarm is the cart `주문하기` (`/order/` in a cart address), kept from M2.
  - The four misses: one-click `구매하기`; a `확인` with no question; the inquiry form;
    a page's own `#` shortcut (limit).

### Cost on steps the guard does not guard (ruling 20)
Release build, Apple silicon, 200,000 rounds after warm-up, 3 runs. Ranges are over the runs.
Bench at `/private/tmp/claude-501/s/554881358648/scratchpad/guard/bench`. It holds a copy of
the old crate and calls `Guard::check` on both.

| step | before | after |
|---|---|---|
| click `검색` (free, with a form) | 15.3–15.7 µs | 8.4–8.6 µs |
| click `좋아요 128` with a 2,000-character article around it | 18.3–18.6 µs | 9.1–9.2 µs |
| 8-step fill batch (8 × `Other`) | 13.0–13.2 µs | 0.04 µs |
| `classify` of a guarded click `결제하기` | 5.4–5.5 µs | 2.8–2.9 µs |

The driver-side half of ruling 20 (lazy `formOf`, `squash` cutting before its regex) is D's
and is not in these numbers.

## Decisions (R2)
1. Ruling 18, "at most 16 new a minute":
   - Above the rate the step still stops with `approval_required`.
   - Its id is handed out but not stored, and `approve` says `Throttled`. A new `Verdict`
     variant or field would have broken the daemon's exhaustive matches.
   - Asking for an approval that already waits never counts against the rate and always
     gets the same id.
2. Ruling 18, "oldest unused": unused means no live token. With 16 a minute, filling the cap
   takes 16 minutes of flooding, and only then can an approval a person has open but not yet
   answered be pushed out.
3. Ruling 11:
   - A radio is never judged (it picks one of several, often a payment method on a checkout
     page).
   - Boxes and options use only the rules marked `choices`. Otherwise `결제` words on method
     options would be false alarms.
   - Nothing is judged inside a form element that has a submit control.
4. Ruling 4: veto scope is per rule.
   - Payment rules: `Verb`.
   - Destructive, account, publish and file rules: `Sentence`. There the veto names the object
     (`검색어 삭제`, `필터 초기화`), and no recall problem was reported.
5. Sentences end at `?`, `!`, `。`, and a `.` before a space or at the end. They do not end at
   a line break: a button often puts its price and verb on two lines, and splitting
   `결제\n수단 변경` would read `결제` alone. Every sentence keeps the amount flag of the whole
   text.
6. Ruling 6: Shift+Enter and Alt+Enter count as a plain Enter. In a single-line field they
   send; in a multiline one they add a line.
7. Ruling 1: the fallback needs a target without letters or digits of its own. A named submit
   whose words say nothing (`쿠폰 적용`) is not given another button's text.
8. Ruling 12: only POST counts. A GET form is a search.
9. Ruling 5: the amount may come from the text around the target. A chat `보내기` next to a
   message that names a price becomes payment instead of publish. Both ask; payment is the
   stricter.
10. Values are bound strictly. A form that had values at approval and none at use, or the other
    way round, is `page_changed`. D must send them in both preflight and act, or in neither.

## Limits (R2, besides the ones in m2-guard.md)
- Page shortcuts (`#`, `e`, Delete on a mail list) are judged only on strict origins
  (ruling 6, limit by the plan).
- A radio group that saves on change is not judged.
- Over 30 values, the ones listed are the first in tree order. A page can put hidden fields
  first; they are still bound.
- Only the first 8 frames are shown; all are bound.
- A modal button other than a yes word (`구매` in a modal that asks to buy) is judged by its
  own label, not by the question.

## Not verified
- Nothing against a real page or the driver: D has not filled the new facts yet, so every
  claim here is on `Site` values built in tests.
- That `review.rs` turns `Throttled` into a useful answer, and the `GET /v1/approvals` route
  itself (D's).
- Precision and recall are on the author's table only.
- The bench numbers are from one machine.
