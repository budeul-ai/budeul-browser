# R2 findings: the approvals guard

Cold review, 2026-12-04, of `crates/nb-guard` and the parts of `nb-driver` and `nb-daemon`
that give it facts. Others were editing `nb-driver` during the review, so its line numbers may
drift by a few lines. "Test" means an assertion in a temporary
`crates/nb-guard/tests/r2_probe.rs` (P1 to P9) that passed against the code as it stood. The
file has been deleted. The known misses in `m2-guard.md` "Limits" are not repeated. Where a
finding is next to one of them, the entry says how it differs.

## Findings, most severe first

1. **critical**: a control named by `value` or `alt` is free when the agent works it with the keyboard.
   - Where:
     - `crates/nb-driver/src/page.js:92-109`: `nameOf` names a button or link by textContent or `title` only, never by `value`, and gives an image's `alt` only when the focus is on the `img` itself.
     - `page.js:260-265`: `factsOf`.
     - `crates/nb-driver/src/element.rs:1670-1677`: the binding for the focused element takes the role and name from page.js, not from the accessibility tree that names refs.
     - `crates/nb-guard/src/classify.rs:384-385`: Enter on a button role goes to `click()`, and `click()` (`classify.rs:355-377`) never reads `form.submit_text`.
   - Steps:
     - On a checkout page that is not on the strict list, the agent uses `<input type=submit value="결제하기">`: `press Tab` until the input has the focus, then `press Enter` or `press Space`.
     - The same works for `<input type=button value="삭제">` and for `<a href="/post/1/delete"><img alt="삭제"></a>`.
   - Verdict: the target has role `button` or `link` and an empty name, so the result is None and the step runs. A click on the same element gives payment/final-ko or destructive. Every way of activating an element should get the verdict a click gets.
   - Fix: name the focused node from the accessibility tree, as refs are named. At the least, add `value` for input buttons and the `alt` and `aria-label` of descendant images in page.js. Also let `click()` fall back to `form.submit_text` when the target is the form's submitter.
   - Confidence: test P1. A focused submit input gives None. A click on that input gives payment, and Enter in a field of the same form gives payment. A focused image link gives None, and a click on it gives destructive.

2. **critical**: an approval covers the button, not what the button sends. The agent fills or changes the amount, the recipient or the body after the person has approved.
   - Where:
     - `crates/nb-guard/src/fingerprint.rs:125-152`. The form part at line 133 is name, action origin, method and submit text. It has no field values.
     - `page.js:202-209`: `fields: kindsOf(controls)` gives the kinds of the fields, not their values.
     - `crates/nb-driver/src/plan.rs:38-49` and `66-110`: preflight treats Fill, Select and Check as leaving the page as it is, and judges the later click on the page before those steps run.
     - `crates/nb-guard/src/facts.rs:99-113`: the facts a person sees contain no values.
   - Steps:
     - The agent sends preflight with `call_id X` and the steps `[fill #amount "10000", click "송금하기"]`.
     - The person is asked to approve the button, and is shown no amount, because the fill has not run yet.
     - The approval is bound to (X, step 2).
     - The agent then runs `act X` with the token and the steps `[fill #amount "1000000", fill #account "...", click "송금하기"]`, keeping the click as step 2 by merging the fills or reordering them.
     - A mail composer works the same way: approve "보내기", then `fill` the To field and the body. So does a cart quantity spinner.
   - Verdict: Approved, and the token is spent. The result should be `page_changed`, a fresh approval, whenever what will be submitted differs from what was shown. If nothing was shown, the person should be shown the values.
   - Not the same as the known "total rewritten in place". There the page changes the facts. Here the agent changes them with unguarded steps in the very call that carries the token, and in the designed preflight flow the person can never see the values.
   - Fix:
     - Put a hash of the non-secret values of the target's form, or of its implied form, into the fingerprint, and show those values in the facts.
     - Have preflight run, or at least describe, the fills that come before a guarded step. Otherwise, refuse a token in an act that fills, selects or checks inside the target's form before the guarded step.
   - Confidence: trace through `plan.rs`, `fingerprint.rs` and `approvals.rs:179-223`.

3. **major**: the confirm-in-context rule reads the modal's title, not its question, so "확인" in nearly every real modal is free.
   - Where:
     - `page.js:248-256`: `contextOf` returns `nameOf(dialog)` first.
     - `page.js:95-104`: that name is the dialog's `aria-label`, the text of its `aria-labelledby`, or its first heading. Only when the dialog has none of these does `contextOf` fall back to textContent cut at 200 characters.
     - `aria-describedby`, which is where the question usually is, is never read.
     - `crates/nb-guard/src/classify.rs:445-453`: `in_context` matches only that string.
   - Steps: `<div role=dialog aria-labelledby=t><h2 id=t>알림</h2><p>50,000원을 결제하시겠습니까?</p><button>확인</button></div>`. The same happens with the titles "주문 확인" and "결제 확인", and with a body longer than 200 characters whose question is at the end. `press Enter` on a focused "확인" goes the same way.
   - Verdict: None. It should be payment/confirm-in-context, which the probe gets when given the body.
   - The known limit is "a modal 확인 whose question the driver did not give". This finding is that the driver withholds the question by design whenever the modal has a title, which most do, so the rule almost never fires on real sites.
   - Fix: make the context the dialog's description (`aria-describedby`), or its text without the heading, and cut that text from the end nearest the buttons. Keep the title as a separate field.
   - Confidence: test P2. The three titles each give None, a body cut at 200 characters gives None, and the full body gives payment. Trace of page.js.

4. **major**: one veto word anywhere in a label or message cancels the rule, which misses ordinary Korean final buttons and confirm messages.
   - Where:
     - `crates/nb-guard/src/classify.rs:312-320`: a veto anywhere vetoes the whole rule.
     - `crates/nb-guard/src/rules.rs:108-165`: PAYMENT_VETO includes 할인, 쿠폰, 혜택, 추가, 선택, 변경, 취소, 결제수단 and 주문취소.
     - `rules.rs:715-731`: the message veto includes 결제수단, 주문취소, 페이지로이동 and 결제를취소.
   - Steps and verdicts:
     - On a checkout page, these labels give None:
       - "할인 적용하고 결제하기", "추가 결제하기", "쿠폰 사용하고 결제하기"
       - "카드 혜택 받고 결제하기", "선택상품 결제하기", "변경된 금액으로 결제하기"
       - "Complete checkout"
       - "정기결제 신청", "자동결제 등록하기", "포인트 충전", "결제를 진행합니다"
       - "월 4,900원 멤버십 시작하기", "예매하기"
     - These dialog messages give None:
       - "선택하신 결제수단으로 50,000원을 결제하시겠습니까?"
       - "결제 후에는 주문취소가 불가합니다. 결제하시겠습니까?"
       - "결제가 완료되면 주문내역 페이지로 이동합니다. 결제하시겠습니까?"
       - "보유 포인트 5,000P가 차감됩니다. 결제를 취소할 수 없습니다. 구매하시겠습니까?"
     - "...can't cancel your order after this. Place order?" gives destructive rather than payment, so a `payment=allow` or `destructive=deny` setting acts on the wrong category.
     - All of these should give payment.
   - Fix:
     - Let a veto cancel only when it governs the matched word. For example, veto when it is the head of the phrase ("쿠폰 적용" with no 결제 at the end), not when it is a modifier before a final "결제하기" or "구매하시겠습니까".
     - Give a question that ends in a payment verb priority over vetoes earlier in the message.
     - Add the subscription, top-up and booking verbs.
   - Confidence: tests P3 and P4. Plain "결제하기" gives payment in the same setup.

5. **major**: "보내기" on a money transfer page is classified as publish, so a publish allowance lets transfers through.
   - Where:
     - `crates/nb-guard/src/rules.rs:358-363`: payment/send-money needs `Needs::Amount`.
     - `rules.rs:580`: publish/ko has `Tail("보내기")`, which needs nothing.
     - `crates/nb-guard/src/guard.rs:404-413`: `need()` honours `Allow` for any reason that is not hard.
   - Steps: on `https://toss.im/transfer/confirm`, with the title "송금" and the context "홍길동님에게 500,000원 보냅니다", click "보내기".
   - Verdict: publish. With `PUBLISH=allow`, `Guard::check` returns Allowed. A StoneTread grant `browser/publish/<origin>` that a person approved once for posting would also cover transfers on that origin. The result should be payment, and a category allowance should never cover another category's act.
   - Fix: check the payment rules, including the amount found in the context or the row, before publish. When an amount appears in the target's context, treat a send verb as payment.
   - Confidence: test P5.

6. **major**: Ctrl+Enter or Cmd+Enter in a compose field, and any other page shortcut, is never guarded.
   - Where:
     - `crates/nb-driver/src/act.rs:363-367`: `Control+Enter` becomes PressEnter, and its modifiers are dropped from the action.
     - `crates/nb-daemon/src/rules.rs:231`: `PressEnter if multiline => Other`.
     - `rules.rs:244`: PressKey becomes Other.
     - `crates/nb-driver/src/keys.rs:190`.
   - Steps:
     - In Gmail compose, a contenteditable, or an X, Slack, GitHub or Outlook textarea: `press Control+Enter` or `press Meta+Enter`. The message is sent.
     - In Gmail's inbox: `press #` deletes and `press e` archives. On a page with a Delete shortcut: `press Delete`.
   - Verdict: Other, so the step runs. Ctrl+Enter never adds a line, so the multiline exemption should not apply to it. It should be judged like Enter in a single-line field: by the form's submit text, the context, or publish/compose.
   - This differs from the known "textarea Enter in chat": that miss is about plain Enter, which the code has deliberately exempted.
   - Fix: pass the modifiers to `judge`, treat a modified Enter as a submit whatever the field, and judge PressKey on the page kind (compose, mail list) when focus is not in a text field.
   - Confidence: trace.

7. **major**: a dialog approval is bound to the page and the message, not to the button that opened the dialog, so it can be replayed on another item's identical question.
   - Where:
     - `crates/nb-guard/src/fingerprint.rs:127-130`: a dialog without a target binds origin, url, document, category, kind and message only.
     - `crates/nb-api` `OpenDialog`: has kind and message only.
   - Steps:
     - On a webtoon or coin shop list page, the person approves "이 회차를 300코인으로 구매하시겠습니까?" for episode 12.
     - Within the TTL, on the same document, the agent clicks episode 13's "구매". The click is free, because its label has no cue. The same question opens, and the agent accepts it with the token.
     - When the approval is not bound to a call (approved without `call_id`), call B can use call A's token.
   - Verdict: Approved. The result should be `page_changed`, or a new question naming the opener.
   - Fix: record the ref, node and context of the step that opened the dialog in the dialog facts, put them in the fingerprint, and show them.
   - Confidence: test P7, an unbound token used from another call.

8. **major**: the guard judges the node the ref names, not the element whose activation runs.
   - Where:
     - `crates/nb-driver/src/find.rs:184-188`: `listable` gives a ref to any non-interactive node with a backend id.
     - `crates/nb-driver/src/tree.rs:596-611`: named images inside controls, and SCOPE containers (form, article, dialog, region, figure, iframe), keep their nodes and refs.
     - `page.js:348-354`: `reaches` accepts any hit inside the target.
     - `crates/nb-guard/src/classify.rs:499-502`: `download()` requires role link.
   - Steps:
     - `<button aria-label="구매하기"><img alt="장바구니 아이콘"><span>...</span></button>`: `find` lists the img, and `click` on its ref lands inside the button.
     - A one-button `<form action=/order>` or a small card `article` whose centre is its "구매" button: `click` on the container's ref.
     - `<a href=/export.zip download><img alt="export"></a>`: `click` on the img.
   - Verdict: the target is role img, form or article, with the img's own name or the container's text. The result is None, or depends on the container's text, and the purchase, submit or download goes through. The verdict should be the one for the activation target: the nearest ancestor that is a button, link or submitter, or `elementFromPoint` at the click point.
   - Fix: in `state()`, resolve the target to the closest activatable ancestor of the hit point, take role and name from that element, and judge that. In `download()`, use the closest link.
   - Confidence: trace. Whether Chromium exposes an `img` under a named button in every case was not run.

9. **major**: the strict rule sees only the top page and the target's own frame.
   - Where:
     - `crates/nb-guard/src/classify.rs:167-201`.
     - `crates/nb-driver/src/act.rs:757-803`: `site()`.
     - `nb-api` `OpenDialog`: no frame URL.
   - Steps:
     - A `confirm()` raised by a PG iframe (stdpay.inicis.com) inside a shop page: accept it. The dialog has no frame origin, so only the shop's origin is checked.
     - A card issuer's frame nested inside the strict PG frame: click its "결제". The target's frame origin is the issuer's, which is not on the list, and the PG frame between them is not looked at.
     - A strict page that opens an `about:blank` popup and writes the pay form into it. The origin is "", so the strict rule is skipped.
   - Verdict: no strict reason, so the result falls back to words, which in these frames are often "확인" or "다음". It should be strict whenever any ancestor frame, the opener of a popup, or the dialog's frame is strict.
   - Fix: carry the chain of frame origins for targets and dialogs (CDP `Page.javascriptDialogOpening` has a frame id), and take an opaque or `about:blank` document's origin from its creator or opener.
   - Confidence: trace.

10. **major**: `reload` re-sends a POST without asking, and is never judged.
    - Where: `crates/nb-driver/src/steps.rs:195-209` sends CDP `Page.reload` with no options; `act.rs:375-381` maps Reload to Navigate, which `crates/nb-daemon/src/rules.rs:244` turns into Other.
    - Steps: after an order or payment POST (a shop's `/order/complete`, or a PG `returnUrl` that is a POST target), `act [reload]`, including on a strict host.
    - Verdict: Other, and the step runs. Chromium's DevTools reload passes `check_for_repost=false`, so the form is re-posted without the "Confirm form resubmission" prompt. On a POST-result document, reload should be judged (or refused) like the submit that produced it.
    - Fix: before reloading, check `Page.getNavigationHistory` and the entry's `transitionType` and method (or keep the method from `Network.requestWillBeSent` for the document). If it was a POST, treat reload as a guarded act with the facts of the page, or refuse it.
    - Confidence: read only. Chromium's behaviour was not run here.

11. **major**: checkboxes and selects that save on change are never judged. Only role `switch` is.
    - Where:
      - `crates/nb-guard/src/classify.rs:327-353`: Select gives None, and Check is judged only for `switch`.
      - `crates/nb-driver/src/steps.rs:602+`: `select` dispatches `change`, which is enough for an auto-saving settings page.
    - Steps:
      - On an account security page, check `<input type=checkbox>` "2단계 인증 사용" off.
      - Select "전체 공개" in a visibility `<select>` that posts on change.
      - Select "자동 연장" for a subscription.
    - Verdict: None. Role switch, with the same name, gives account. It should get the same judgement as a switch when the control's form has no submit control, or when the change is saved without a submit.
    - Fix: judge Check and Select by words when the form or implied form has no submit button. The daemon already has `form.submit_text` and `implied`.
    - Confidence: test P6.

12. **minor**: Enter in a field is judged by the form's default button, not by what submitting the form does.
    - Where: `crates/nb-guard/src/classify.rs:381-400`, and `page.js:197-198`, where the first submit control in tree order is used.
    - Steps: on a checkout `<form action=/pay>` whose first submit control is "쿠폰 적용" and whose real "결제하기" is a `type=button` with a script handler, or whose submit listener posts the payment, press Enter in the coupon field. A form with no submit control at all behaves the same.
    - Verdict: None. On a page the guard knows as a checkout, Enter in a form whose action or submit listener pays should get the payment judgement.
    - Fix: when the default button is vetoed or missing, judge by the form's other buttons, its action path and the page kind, and fall back to asking on a checkout page.
    - Confidence: test P9.

13. **minor**: facts are checked against one moment, and the act happens at another.
    - Where:
      - `crates/nb-driver/src/steps.rs:263-271`: the facts are read in `shaped` before the scroll, quads and hit test in `point`, and `mouse` is sent after `guard` without any re-check.
      - `crates/nb-driver/src/element.rs:1111-1214`: `drawn` waits up to 100 ms for frames in other processes, such as PG iframes.
      - `steps.rs:569-589`: `press` reads the focus, guards, then sends the key to whatever has the focus by then.
    - Steps: a page that swaps the button under the point, or moves the focus, between the facts and the press (scroll handlers, lazy-mounted PG frames).
    - Verdict: approved or free for element A, while the act happens on element B. The facts and the input should be one step: re-check at the point (`elementFromPoint` equals the target, or the focus is unchanged) immediately before `Input.dispatch*`.
    - Fix: move the hit test after `guard`, compare it again right before `mouse`, and for keys re-read the focus id just before dispatch.
    - Confidence: trace. The race was not timed.

14. **minor**: names, submit texts and context are cut far below the fold limit.
    - Where:
      - `page.js:5-8`: `squash` cuts at 80 characters by default.
      - `nameOf`, `says` and `submit` are cut at 80, `text` and `context` at 200, and the binding name at 500.
    - Steps: `<button>상품명 ... 옵션 ... 외 3건 50,000원 결제하기</button>` longer than 80 characters, worked through focus and Enter.
    - Verdict: the name ends in "…" before "결제하기", so Tail and Whole fail and the result is None.
    - This differs from the known 4096-character limit: these cuts are 80 to 500 characters.
    - Fix: keep both ends of a long name (head plus "…" plus tail), or raise the cut to the fold limit.
    - Confidence: trace.

15. **minor**: Space on a button without a role is Other, while Enter on it is judged.
    - Where:
      - `crates/nb-daemon/src/rules.rs:287-294`: `space_on`.
      - `page.js:260-262`: the role falls back to the tag name, such as `div`.
    - Steps: `<div tabindex=0 class=btn onkeydown=...>결제하기</div>`: focus it, then `press Space`.
    - Verdict: Other. Enter on the same div is judged through the Unknown path. Space should go the same way.
    - Fix: map Space on an Unknown role to PressEnter when it has no form, as `enter()` already does.
    - Confidence: trace.

16. **minor**: look-alike folding misses small capitals and letterlike symbols.
    - Where: `crates/nb-guard/src/fold.rs:143-171`. U+1D00 to U+1D2B and U+2100 to U+214F are not folded, and neither are the double-struck letters in U+1D538 and onward.
    - Steps: buttons labelled "ᴘᴀʏ ɴᴏᴡ", "ℙ𝕒𝕪 𝕟𝕠𝕨" or "ᴘʟᴀᴄᴇ ᴏʀᴅᴇʀ".
    - Verdict: None. These should fold to "pay now" and "place order".
    - Fix: apply NFKC (which takes the mathematical alphanumerics and ℙ) before `look_alike`, and add the small capitals to the table.
    - Confidence: test P8.

17. **minor**: the approval facts do not show where the act goes.
    - Where: `crates/nb-guard/src/facts.rs:99-113`. `step_facts` drops the target's href, its frame origin, the form's action origin and the dialog's opener. The daemon adds back only the reason and the context.
    - Steps: a shop page with a PG iframe, or a link whose href is another origin.
    - Verdict: the person sees the top page's origin and URL, so an approval reads as if it were for the shop when the act is in the PG frame or sends to another host. The bound facts should be the facts shown.
    - Fix: include `frame_origin`, `form.action_origin` and `href` (with secrets stripped) in `StepFacts`.
    - Confidence: trace.

18. **minor**: the agent can flood the pending store, and the facts of a pending approval can change before it is approved.
    - Where:
      - `crates/nb-guard/src/approvals.rs:124-140`. At 256 entries `pop_front` evicts the oldest, and a deduplicated `ask` replaces the facts.
      - `crates/nb-daemon/src/http/review.rs:107-140`.
    - Steps:
      - The agent preflights or acts on 256 different guarded targets, for example the same button with different contexts.
      - The approval a person has open is evicted, and approve returns 404.
      - A repeated `ask` with the same fingerprint but a new title replaces the facts the person reads. The title is not bound.
    - Verdict: the person's approval fails, or is given on facts that are no longer the ones displayed. There should be a per-caller cap and rate limit, eviction should never take the approval a person has open, and the facts should be frozen at the first ask.
    - Fix: cap pending entries per call and caller, keep the first facts, and put the title in the fingerprint or drop it from the facts.
    - Confidence: trace.

19. **minor** (latent): two types would print the token if ever formatted with Debug.
    - Where:
      - `crates/nb-api` `ActArgs` (`act.rs:21`) derives `Debug` including `approval`.
      - `crates/nb-driver` `StepSite` derives `Debug` including `approval`.
      - nb-guard's own `Site` hides it.
    - Steps: any `tracing::debug!(?args)` or `{:?}` in an error path added later.
    - Verdict: the token would appear in logs or error texts. Nothing logs these types today.
    - Fix: wrap the token in a type whose `Debug` prints `nbt_…`, as nb-guard does.
    - Confidence: read.

20. **minor**: the guard costs work on steps it does not guard.
    - Where:
      - `crates/nb-guard/src/classify.rs`: `PageKind::of`, which folds the title and splits the address, runs for every step, including Other and Select.
      - `page.js:5-8`: `squash` runs `/\s+/g` over the whole textContent before cutting. For context this is an `article`, `li` or `tr`, so the whole blog post or row runs through the regex.
      - `page.js:187-235`: `formOf` builds `Array.from(form.elements)` and, for fields outside a form, makes up to six `querySelectorAll` calls on every click, fill, select and check.
    - Steps: clicking a "like" button inside a long article, or filling a field in a 300-field form.
    - Verdict: unguarded steps pay for facts that only guarded steps need, and the cost grows with the size of the page.
    - Fix:
      - Classify the action first and skip `PageKind` for Other.
      - In `squash`, cut before replacing, using a bounded slice such as `value.slice(0, max * 4)`.
      - Compute `formOf` lazily, only for Click, Enter and Check.
    - Confidence: read.

21. **minor** (possible): focus inside an out-of-process iframe that is not tracked is reported as the iframe element.
    - Where: `crates/nb-driver/src/element.rs:1588-1677`. `focused()` follows open shadow roots and the frames it has sessions for.
    - Steps: a payment iframe in another process, without a session attached yet, holds the focus on its "결제" button. The agent runs `press Enter`.
    - Verdict: the target is role iframe, so the result is None, while the key goes to the button inside the frame. The result should fail closed when the focus is in a frame the driver cannot see into.
    - Fix: when the focused element is an `iframe` or `frame`, return Unknown and refuse, or attach to the frame and continue.
    - Confidence: read.

22. **minor**: Enter with the focus on the body is free while a custom modal listens for keydown.
    - Where:
      - `crates/nb-driver/src/steps.rs:569-582`: no focus gives no target.
      - `crates/nb-guard/src/classify.rs:381-400`: no target and no form gives None.
    - Steps: a custom modal "결제하시겠습니까? [확인]" that does not take the focus, but whose script confirms on `keydown Enter` on `document`. The agent runs `press Enter`.
    - Verdict: None. When a visible dialog or alertdialog is open, Enter should be judged like its default (first or primary) button.
    - Fix: with no focus, look for an open modal and judge its primary button.
    - Confidence: trace.

## Checked and found sound

- Token replay: a spent token is refused as `Used` and kept for an hour to say so.
- Token expiry.
- A token used on another address or document gives `page_changed`.
- A row is bound by node id, so another row with the same button gives `page_changed`.
- A daemon restart: everything is in memory, nothing survives, and document numbers are not reused.
- Guessing: the token is 256 bits, `nbt_` plus 64 hex characters, compared in constant time. Ids carry no secret.
- The token does not reach the journal (stripped before the fingerprint, `nb-daemon/src/http/tools.rs:79-90`), the trace or any error text.
- Host normalisation: case, trailing dot, port, userinfo, punycode and `blob:` are handled. The user-set list parser refuses paths, `@`, `*` and spaces.
- Policy:
  - An unknown value fails at start, and a missing category defaults to ask.
  - `deny` beats the hard rules, and `allow` does not open a hard reason.
  - Preflight and the real check call the same `classify`. Where they can disagree (preflight treats Select and Check as leaving the page as it is), the only result is an extra round, never a pass.
- The guard fails closed when `state()` or `focused()` errors.
- A later step cannot ride on an earlier approval in the same act, beyond the designed follow-on, which is a known limit.
- Labels are mapped to their controls before judging (`page.js` `state()`).
- A form is associated the same way through shadow roots.
- Enter pieces inside `type` are judged as `press Enter`, and the focus is re-read after typed text.

## Not got to

- `nb-e2e` and its fixtures, and running page.js in a real browser. All the driver-side claims are traces.
- The live view and a person's control interplaying with pending approvals.
- The full `capture` and `rebind` race when a ref goes stale between the facts and the act.
- The token handling in the CLI and MCP adapters (`nb-cli`, which others were editing).
- The contents of a trace file on disk. Only the code that writes it was read.
- A survey of real Korean checkout and transfer wording beyond the probes above.
- x86 builds and timing.
