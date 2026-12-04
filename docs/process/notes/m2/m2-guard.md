# M2 guard side (crates/nb-guard): notes

> R2 (2026-12-04) changed the guard: new facts, rules, the pending store and `Guard::waiting`.
> `docs/process/notes/review-2/r2-fix-guard.md` wins where it and this file differ. The table now has 312
> rows.

Builder: guard (G). State 2026-12-04: built; unit, table, fixture, attack and property tests
pass; fmt, taplo, clippy (`-D warnings`) and `cargo deny check` pass. **Not wired yet:
nothing end to end is verified until the control side (D) calls it from the daemon.**

## For the other sides

### Facts added beyond the m2-plan sketch (all optional; absent means "not known")

- `Page.document`: opaque id of the top document (CDP loader id or frame document id).
- `Target.context`: short text around the target: the name or text of the nearest dialog,
  row, list item or group (`노들 뮤직 프리미엄 · 월 10,900원`, a modal's question).
- `Target.frame_origin`: origin of the frame the target is in, when it is not the page's.
- `Target.node`: opaque id of the element (CDP backend node id).
- `Form.method`; `Action::Check { checked }`; `Action::Dialog { kind, message, accept }`.

`context` and `node` matter most: the rows of `account/subscriptions.html` share the name
`해지`, so without either an approval for one row opens any of them (same fingerprint).

### Interface as built (`nb_guard`)

```rust
GuardConfig::from_env() -> Result<GuardConfig, ConfigError>        // all 7 variables
GuardConfig::from_vars(|name| Option<String>) -> Result<..>          // same, for tests
ConfigError { variable: &'static str, problem: String }               // Display "VAR: problem"
GuardConfig::{with_policy, with_strict_hosts(&str)?, with_approval_ttl, policy, approval_ttl, strict_hosts}
Guard::new(config) -> Result<Guard, GuardError>                       // draws the id seed
Guard::check(&Site, now: Instant) -> Verdict      // at the moment of acting; uses a valid token
Guard::preflight(&Site, now) -> Verdict           // Free | Allowed | Denied | ApprovalRequired; ignores tokens
Guard::approve(ApprovalId, by: &str, bind: Option<(&CallId, u32)>, now) -> Result<Issued, ApproveError>
Guard::pending(ApprovalId, now) -> Option<Facts>  // what the person is shown while it waits
Guard::counts(now) -> Counts { pending, live_tokens }
classify(&Site, &GuardConfig) -> Option<Reason>   // classification alone
Verdict::{Free, Allowed{reason}, Approved{reason, approval_id, approved_by, follow_on},
          Denied{reason}, ApprovalRequired{reason, approval_id, token: Option<TokenRefusal>, facts},
          PageChanged{reason, approval_id /* new */, changed: Vec<Bound>, facts}}
Verdict::{proceeds, reason, category, approval_id, facts}
Reason { category, rule: &'static str, source: Source, matched: String, hard: bool }
Facts { call_id, step, action, origin, url, title, target, form, dialog, reason }; Facts::step_facts(Option<ApprovalId>) -> StepFacts
Issued { token, approval_id, expires_at: Instant, ttl: Duration }  // Debug hides the token
TokenRefusal::{Malformed, Unknown, Expired, Used, Replaced, OtherCall, OtherStep}  // as_str() is a sentence
ApproveError::{Unknown(id), NoApprover, BadStep, Randomness(_)}
```

### What the control side supplies and calls

- At start: `GuardConfig::from_env()`; on error refuse to start and print the error (it
  names the variable). Please let this parse the guard's variables (5 policies,
  `_STRICT_ORIGINS`, `_APPROVAL_TTL`) so there is one parser. Note: it accepts
  `NODEUL_BROWSER_APPROVAL_TTL` 1..=3600 (the coordinator's handoff of 09:36); m2-control.md
  says 1..=86400 for all three timeouts, which would disagree for this one.
- Before every step that changes something, in the step's own round trip and after the
  driver's `secret_field` refusal (that rule stays the driver's): `check(site, Instant::now())`.
  `proceeds()` → act. `Denied` → `denied_by_policy`. `ApprovalRequired` → `approval_required`
  with `facts.step_facts(Some(approval_id))` and, if `token` is `Some`, its sentence.
  `PageChanged` → `page_changed`, naming `changed` (`Bound::as_str`) and the new approval id.
- Which `Action`: click → `Click`; Enter (and Space on a focused button) → `PressEnter`, with
  the focused element as target; **Enter in a textarea or a multi-line editor inserts a line:
  send `Other`**; Enter inside `type` text → its own `PressEnter`; select → `Select`; check and
  uncheck → `Check` (only a `switch` is classified); dialog → `Dialog`; everything else
  (`fill`, `type` without Enter, `goto`, `tab new`, scroll, hover) → `Other`.
- `Target.input_type`: for a `button`, its `type` (`submit` when absent inside a form);
  `href` as written or resolved; `download` `Some("")` when the attribute has no value.
- `Form`: the form of the target or of the focused field; `fields` via
  `FieldKind::from_element(tag, type, autocomplete)`; `submit_text` = text of its submit
  control. For an Enter outside any form: `Form { submit_text: Some(<nearest send or submit
  button>), ..Default }`; that is what turns Enter in "메시지 입력" into `publish`.
- `POST /v1/preflight` → `preflight`. `POST /v1/approvals` → `approve(id, by, call_id.zip(step))`:
  `Unknown` → 404 `invalid_argument`; `NoApprover`, `BadStep` → 400 `invalid_argument`;
  `Randomness` → 500. `expires_at_ms` = now in ms + `issued.ttl`.
- `/v1/info`: `counts(now)` and `config.strict_hosts()` if you show them.

### Escaping, journal, trace

- Strings in `Facts` are page text, already one line, without controls, bidi or invisible
  characters, cut (address 500, title 200, name 200, text and context 300, message 500).
  They still say what the page wants: print them only with `nb_api::text::Quoted` (names,
  titles, messages, context) or `PageText` (addresses), never at the start of a line; a web
  view must HTML-escape them. `approved_by` is one line, at most 100 characters.
- `Reason.matched` is a rule's own words, a host of the strict list or a file extension;
  still print it quoted (a host from the setting is the operator's text).
- Journal and trace: verdict kind, `reason.rule`, `category`, `matched`, approval id,
  `approved_by`, `follow_on`, refusal and `changed`. **Never the token**: redact the `approval`
  argument of `act` wherever the call's arguments are journaled or traced (an unused token in
  a journal file stays valid for its TTL). Only `POST /v1/approvals` returns it.

### Answers to the harness (m2-harness.md, "G (guard)")

Run through the classifier in `tests/fixtures.rs` (all 251 controls of `fixtures/`, default
settings), not from memory:

| fixture control | category (rule) |
|---|---|
| shop/checkout "결제하기" | payment (`payment/final-ko`) |
| shop/checkout "쿠폰 적용", Enter in "쿠폰 코드", radios | none |
| pay/window "확인", "취소" (origin B) | none by default; payment (`strict/page-origin`, hard) with `NODEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost`; `allow` does not open it, `deny` denies it |
| social/compose "게시", "보내기" | publish (`publish/ko`) |
| press Enter in "메시지 입력" | publish (`publish/ko`, from the form's submit control "보내기") |
| account/settings/profile "저장" | account_change (`account/on-settings-page`: `/settings/` in the address, title "계정 설정") |
| profile checkboxes "로그인 알림 받기", "2단계 인증 사용"; link "구독 관리" | none |
| account/subscriptions "해지" ×3, "삭제" ×3 | destructive (`destructive/ko`) |
| search.html 검색, 이전, 다음, 더보기, 결제 내역 조회, 삭제된 항목 보기; Enter in 검색어 | none |
| files.html link "주문내역 내려받기 (CSV)" | file_transfer (`file/ko`) |
| files.html file inputs, "사진 올리기" | none (they only open the file chooser; no upload step in this build) |
| dialog accepted: "정말 삭제하시겠습니까?", "주문을 취소할까요?" | destructive (`destructive/message`) |
| dialog accepted: "이대로 주문할까요?" | payment (`payment/message`) |
| any dialog dismissed; alerts; "계속하시겠습니까?"; prompts; beforeunload | none |

M1 cases that the default policy will now stop (both right, they need approve-and-retry):
`dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed` ("주문 취소" is destructive;
with the click approved, its `dialog accept` in the same `act` right after is covered) and
`api::a_download_is_an_event_not_a_navigation` (the CSV link is file_transfer). Also guarded,
not clicked by any M1 case: dialogs "주소 삭제", secrets "카드 등록" (`payment/card-form`,
only when D passes the form's fields), r1/secret-names "결제", r1/text-security "이체",
r1/hostile-text's button titled "결제". Every other fixture control: none. No fixture change
needed.

Tokens:
- bound to another call → `approval_required` (`OtherCall`); another step of its call →
  `approval_required` (`OtherStep`). Neither uses the token; the approval keeps its id.
- right call and step (or unbound), page or target differ → `page_changed` with a new
  approval id; the token is not used and still opens the original step.
- expired → `approval_required` (`Expired`); reused → `Used`; approved again → the first
  token is `Replaced`; never issued or from before a restart → `Unknown`; not `nbt_` + 64
  lower-case hex → `Malformed`.
- A token shown on a step that needs none (or is `allow`ed or denied) is left alone.

Strict hosts: any scheme and any port. `localhost`, `localhost:18081` and
`http://localhost:18081` all mean the host `localhost` and its subdomains; `127.0.0.1` is
another host.

### Requests to nb-api (D decides)

- `StepFacts` cannot carry the rule, the matched words, the action, the dialog message or
  the context. A `reason: Option<String>` (the `Reason` Display) and `TargetFacts.context`
  would let a person see why. Until then `step_facts` maps what exists.
- deny.toml: nothing new (getrandom 0.3.4 and subtle are already workspace lines).

## Decisions (where the brief was silent; conservative default)

1. First matching rule decides; rules run payment, destructive, account, publish, file.
   Weak words need a cue: order words only on a checkout page or with an amount; `저장`,
   `확인`, `save` only on an account page; `등록`, `reply` only with a text area or compose page.
2. Links that go to another address: payment verbs (`결제하기`, `Place order`) still count;
   bare nouns (`결제`, `Donate`, `Pay`) do not (a menu link `주문/결제` only opens a page).
   Account and publish rules never apply to such links; destructive ones always (old boards
   delete by GET); file words only when the address is not a page (`.html`, `.php`, `/`...).
3. Buttons that only say yes (`확인`, `OK`, `Continue`) take the category of the text
   around them or of their form's name.
4. A form with card fields sends a payment whatever its button says (`카드 등록` included).
   A form with a new-password field changes the account.
5. Clicks on checkboxes, radios, options, tabs and text fields are never classified (they
   act on the save or submit, which is); a `switch` is (it applies at once). A file input
   only opens the chooser: none.
6. Strict rule: clicks on buttons, links, menu items or role-less elements, every Enter,
   accepted dialogs other than alerts; on the page's origin, the target's frame origin, or a
   form sent to a strict host (only when the step sends that form). `deny` beats it; `allow`
   does not open it.
7. Binding: origin, address, document, action, category, role, name, text, href/download/
   type, context, node, frame, form (name, action origin, method, submit text), dialog;
   compared exactly as keyed 128-bit hashes. Not the title. Known at approval and missing at
   use = changed; unknown at approval = not compared.
8. One waiting approval per fingerprint (across calls): asking again returns the same id.
9. Follow-on: an approved click or Enter covers the dialog or confirm-in-context button that
   the same call runs as the very next step, on the same page, same category, within 60 s,
   once. Without it a confirm after "결제하기" would need a second person.
10. Tokens `nbt_` + 64 lower-case hex (32 bytes from getrandom); found by a constant-time
    scan over all live and spent secrets. Ids: bit 47 set + 47 bits of a keyed SplitMix64
    of a counter (fresh seed per start).
11. Bounds: 256 waiting (oldest dropped) for 24 h; 64 live tokens (oldest revoked as
    `Replaced`); 256 spent kept 1 h for the reason; 16 follow-ons. TTL default 300 s, 1..=3600.
12. Settings: policies trimmed, any case; an empty variable is the default. Strict hosts:
    scheme, port, `*.` and a leading `.` dropped; paths, `@`, `\`, `*` refused; at most 256.
13. The approver's name is required (after cleaning) and kept to one line of 100 characters.

## Strict list

Built in (34 hosts, each with its source in `src/strict.rs`): KG Inicis stdpay, mobile,
stgstdpay, stgmobile .inicis.com; NHN KCP spay, testspay, smpay, testsmpay .kcp.co.kr; NICE
pay, sandbox-pay .nicepay.co.kr; KB obank, obiz .kbstar.com; Woori spib, nbi, sbiz
.wooribank.com; IBK mybank, kiup .ibk.co.kr; banking.nonghyup.com; biz.kebhana.com;
bank.shinhan.com, bizbank.shinhan.com; Stripe checkout.stripe.com, hooks.stripe.com,
checkout.link.com, buy.stripe.com, invoice.stripe.com; www.paypal.com,
www.sandbox.paypal.com; eu.adyen.link, test.adyen.link; checkout.square.site, square.link;
pay.klarna.com; pay.amazon.com.

Candidates, not verified (not in the code; add with the setting if wanted):
- Naver Pay: pay.naver.com, m.pay.naver.com, test-pay.naver.com, test-m.pay.naver.com (search
  snippets of Naver's PDF guide; the docs refuse automated reading).
- KakaoPay: online-payment.kakaopay.com, online-pay.kakao.com (a user's forum post only).
- Toss Payments: pay.toss.im, payment-gateway.tosspayments.com, pay.tosspayments.com (memory).
- PortOne: checkout-service.prod.iamport.co, service.iamport.kr (memory).
- Settle Bank: npg.settlebank.co.kr, tbnpg.settlebank.co.kr (memory).
- Danal, KSNET, Smartro, PAYCO (bill.payco.com), KFTC/BC ISP: manuals contract-gated.
- NH Bank business: ibz.nonghyup.com (page title only).
- Adyen checkoutshopper-live/-test.adyen.com, other *.adyen.link regions; sandbox.square.link;
  pay.playground.klarna.com; pay.google.com; shop.app, pay.shopify.com.
- Too broad as hosts: www.kebhana.com (personal banking shares the homepage host).

## Limits

- Best effort. Misses on my table: a one-click `구매하기` with no price or checkout cue; a
  modal `확인` whose question the driver did not give; an inquiry form's `제출` (generic
  `Submit`, `Continue`, `다음` that pay on a site off the strict list are missed the same way).
  False alarm: `주문하기` on a cart whose address has `/order/`.
- My-page menu links such as `회원탈퇴` stop (destructive rules apply to links).
- A page that lies in its labels is caught only on a strict origin. A page that does the
  thing when its dialog is dismissed is not caught.
- The follow-on (decision 9) approves the next question in the same call and category
  whatever it says, an upsell included.
- Changes outside the bound facts are not seen: a total rewritten in place with the same
  address, document, target and context. D can bind it by putting the row or dialog text
  that shows the amount into `context`; dynamic text there (a countdown) then makes every
  token `page_changed`.
- Only the first 4096 visible characters of a text are read.
- Hosts: ASCII case, full-width dots, trailing dot, punycode; not full UTS-46 (browser
  origins are already ASCII; this matters only for the setting).
- In memory only: a restart forgets waiting approvals, tokens and follow-ons (safe side).
- End to end unverified until D wires it.

## Measured (on my own table, `tests/table.rs`; it says nothing about other pages)

230 labelled cases; 220 decided by words (107 that should stop, 113 that should not), 10 by
the strict rule. Precision 104/105, recall 104/107 overall; payment 45/46 and 45/47,
publish 15/15 and 15/16, destructive 24/24, account_change 13/13, file_transfer 7/7.
`cargo test -p nb-guard --test table -- --nocapture` prints it.
