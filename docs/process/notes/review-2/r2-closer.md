# R2 closer

Closer (Opus), 2026-12-04, from 13:14. Owns nb-driver, nb-daemon, nb-api and new pages under
`fixtures/r2/` and `fixtures/real/`. Works on the checkout; nothing committed. Image
`localhost/budeul-browser:closer`, container `budeul-browser-closer` on 127.0.0.1:17322,
`CARGO_TARGET_DIR=target/closer`. Scripts in `scratchpad/closer/` (below, "Left in place").
D's account of the round is `m2-control.md`, section "R2 fixes"; this file picks up where it
stops.

## The items

"Chromium" means a script against my container (Chromium 156, the fixture site inside it);
"test" a unit test of the crate. "Mutated" means the test was run with the fix taken out
(`mutate.py`) and failed.

| item | state | how it is proved |
|---|---|---|
| B1, a ref whose name has a gap or ` · ` | done | D's tests `a_ref_whose_name_the_outline_drew_apart_is_acted_on`, `a_name_is_the_same_with_or_without_the_gaps_the_outline_writes`. Chromium (`b1.py`): the five buttons of `real/joined-names.html` all click ok and the page says so; on `r2/joined-pay.html` ("12,000원" and "결제하기" drawn apart) preflight and act both answer `approval_required`, target name "12,000원결제하기", and the click with the token reaches `/echo`. Naver Map: `button "노들섬 · 복합문화공간"` clicked ok |
| B2, finding H ("no change seen yet") | done | D's tests (settle.rs, steps.rs, nb-api). Chromium: `real/late-route.html` gives "settled after ~303 ms; no change seen yet" and the old page, 3 of 3 runs, as ruled; `r2/late-change.html`: route at 200 ms and drawing at 250 ms shows the new page after ~770 ms, route 250/draw 280 the same, route 100 with a fetch of 800 ms the same; "아무 일 없음" gives `no_change`, "바로 바뀜" none; a click on a text field, Tab and `type` never get the line, Enter with no effect does, and in the middle of a batch the line reads "settled after 104 ms; no change seen yet". Naver Map: the click on a place name answers with the place panel in the same result |
| B3, bot checks | done | D's tests; new test `a_preflight_refuses_what_a_bot_check_refuses` (mutated). Chromium (`b3.py`, `b3s.py`, final build): the four block and check pages of `real/` and the five widget pages carry the note; `press`, `type`, `fill`, `click` and Space are refused `bot_check`, in `act` and now in `preflight` (HTTP 409, the same sentence); `wait`, `reload`, `goto` then `back`, `snapshot`, `hover` and `scroll` work; `real/recaptcha-badge.html` has no note and takes input. A page answered 403 or 503 with `cf-mitigated: challenge` (my status server in the container) gets the note and the refusal; 403 without the header, and 200, are ordinary. `upload`: there is no upload step or tool in this build (file choosers are intercepted), so nothing to refuse; see "For the documents" |
| G9, opener of a blank or `blob:` page, dialog in a frame | done | new tests `a_page_without_an_origin_is_judged_under_its_opener_s`, `a_dialog_raised_in_a_frame_is_judged_with_the_frames_around_it` (both paths of each mutated). Chromium (`g9.py` on the new `r2/guard-opener.html`): the `about:blank` popup and the `blob:` popup each give `opener_origin` "http://127.0.0.1:18080" in preflight and "opened by …" on the approval line; a dialog raised in the frame of `r2/guard-frame.html` (another process) gives `frames: ["http://localhost:18080"]` and "in a frame of http://localhost:18080" |
| B4, a click scrolls an `overflow: hidden` box | done | new test `a_click_that_fails_leaves_no_scroll_behind` (mutated); `an_element_of_no_size_is_clicked_at_what_it_shows` follows the new mechanism. The page-script half has no unit test (the test kit answers page helpers in Rust): container proof on the new `r2/hidden-scroll.html` and `r2/frame-below.html`, before and after, below |
| G13, the target looked at again before the input | **fixed further**, done | Chromium before: the look came before the mouse move. On `r2/guard-inner.html?moving` 3 of 40 clicks landed on the cover; with `?hover` (the page shows the cover on `mousemove`) every click landed on it, reported ok. Now the click is looked at again once the mouse is there, right before the press. New test `a_click_is_looked_at_again_once_the_mouse_is_there` (mutated twice: without the look, without the put-back). Chromium after: `?hover` 3 of 3 stopped, cover 0; `?moving` 60 clicks, 53 ok all on the button, 7 stopped, cover 0. Since the ruling of 14:34 a cover is `obscured` (see "After the ruling of 14:34") |
| G8, inner node | done for `act`; preflight differs | Chromium (`t1.py`, `r2/guard-inner.html`): a click on the card (`role=button`, "12화 보기") whose middle is an inner button "삭제하기" stops `approval_required` on `button "삭제하기"` (destructive), nothing pressed. `preflight` of the same step answers `allowed` with the card as target: it judges the element the ref names, because the point is known only after the element is brought into view, which preflight must not do. The act is the safe side; see "Open" |
| G17, link address | done | Chromium: preflight on `link "회원 탈퇴"` answers `approval_required` with `href` "http://127.0.0.1:18080/r2/guard-inner.html?account=delete", and the act's line says "goes to http://127.0.0.1:18080/r2/guard-inner.html?account=delete" |
| A2, `GET /v1/approvals` | done | Chromium (`t2.py`): the waiting approval is listed with category `payment`, its target, its form values (the card password as `<hidden>`), `asked_at_ms` ≤ `expires_at_ms`, `approved` false, then true after the approval; a second approval gives a second token, and the first token is then refused `approval_required` |
| A4, the 17th new approval of a minute | done | Chromium: approving 18 more new approvals made within the same minute: 15 × 200, then 429 `busy` three times |
| A3 / L2, take naming a live token | done | Chromium (`t3.py`): an id nobody holds and a viewer's id each give 400 `invalid_argument`, control stays `agent` |
| L1, revoking the token that holds the browser | done | Chromium: `DELETE /v1/live-tokens/{id}` answers 200, control `agent`, `last_human.ended` `revoked`; events `take` then `revoked`; the same again 404; a non-number 400 |
| L4, expired link, last connection closed | done | Chromium with a real WebSocket (token in `Sec-WebSocket-Protocol`): a controller link of 3 s takes the browser; after its expiry, with the socket open, control stays `human` (L's rule: a connection that holds control lasts until the hand-back or until idle); when the socket closes, control goes back with `ended: left`. Left open, the server closed it after 10 s and control went back, `left` |
| W2, no pictures after a person, none on strict origins | done | Chromium (`t4.py`): after take and release the first act skips both pictures (`after_person`), a `goto` to a new document keeps its after picture, the next act has both. With `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost`: pictures of localhost:18081 are skipped `strict_origin`, those of 127.0.0.1 kept |
| W3, bounded records | done | Chromium: a `goto` to an address of 270 KB (refused by the fixture server, `navigation_failed`) leaves a record of 6,512 bytes; a `fill` of 20,000 characters one of 473 bytes |
| W5, the before picture | done | Chromium: the before picture of an act is byte for byte the after picture of the act before it (28,879 bytes) |
| W6, a picture that never comes | tests only | not reachable from outside: Chromium answers a screenshot as soon as its renderer draws, and a renderer that stalls right after an act ends cannot be timed without stalling the act itself. D's test `a_slow_picture_holds_up_only_its_own_record` |
| W8, cancelling a preflight | done (cancel); shutdown half tests only | Chromium (`t5.py`): a preflight waiting behind a 3 s act is cancelled by `POST /v1/cancel` (200, `cancelled: [id]`) and answers 503 `cancelled` after 0.51 s; the act ends ok. Shutdown: D's test only |
| T1 (Naver Map) | done | real page, below |
| T4 (Kakao Map) | done | real page, below |
| Coordinator 14:01 item 1, hover menu | **fixed**, done | cause and fix below. New test `a_target_gone_after_a_scroll_for_it_says_the_scroll_may_have_closed_it` (mutated). `selects::hover_opens_a_menu_whose_links_then_appear` 20 of 20 against my image |
| Coordinator 14:01 item 2, tool descriptions | done | `schema.rs`: SNAPSHOT and ACT say what R2 added; `descriptions_say_what_the_model_must_know` asserts each mark and code |
| Coordinator 14:01 item 3, preflight on a check | done | as B3 |

## What changed and why

- `crates/nb-driver/src/page.js`: the helper `center` is gone. New `reveal(middle, fresh, rect)`
  and `unreveal()`, section "Bringing an element into view". `reveal` moves only what a
  person can scroll: a box whose overflow is `auto`, `scroll` or `overlay` on that axis, and
  the page unless its overflow is `hidden` or `clip`; it stops at a `position: fixed`
  ancestor; a box whose move did not move the target is put back. It notes where each box
  was the first time it moved in the step, and `unreveal` puts them back in reverse. Unless
  the middle is asked for (the second round of `point`, and the `scroll` step to an element),
  a target with any part in view is not moved; one wholly out of view is brought to the
  middle. Before, the browser's own `DOM.scrollIntoViewIfNeeded` and `scrollIntoView` moved
  every ancestor, `overflow: hidden` boxes too (B4).
- `crates/nb-driver/src/element.rs`: `reveal` (walks up through frames: the frame element in
  the parent document is revealed with the target's rect), `center`, `unreveal`, `show`
  through `reveal`; `point` and `part` collect what moved. `mouse` is split into `mouse_to`
  and `click_at`. A target found with no area after the step scrolled for it says "once the
  page was scrolled to show it (a menu that the pointer held open may have closed then; hover
  over it again)".
- `crates/nb-driver/src/steps.rs`: `puts_into_page` (one list of the steps a bot check
  refuses, for `act` and `preflight`); `aimed` returns `Aimed` (the point, the element the
  press works, what moved) and puts back what moved when the step stops before its press;
  `pressed` moves the mouse, looks again, then presses (G13); `judged_at` gives back the
  worked element. Five new tests, one changed (above).
- `crates/nb-driver/src/act.rs`: the bot check through `puts_into_page`.
- `crates/nb-driver/src/plan.rs`: preflight asks the bot check for the same steps (B3 ruling).
- `crates/nb-api/src/control.rs`: the approval line of a page without an origin
  (`about:blank`) read `page "…" ·  · …`; the origin and its ` · ` are left out when empty.
  Test case added to `a_guarded_step_shows_where_it_goes_and_what_it_sends` (mutated).
- `crates/nb-api/src/schema.rs`: SNAPSHOT says what `[note]`, `[bot check: for a person]`,
  `options=N`, ` · ` and `[not shown]` mean; ACT says `bot_check`, "no change seen yet" and
  `busy` (about 50 words in all).
- New fixtures, all in `fixtures/r2/`: `joined-pay.html` (B1 with the guard),
  `late-change.html` (B2: `route`, `draw`, `fetch` in the query), `guard-opener.html` (G9:
  `about:blank` and `blob:` popups with a payment form), `hidden-scroll.html` (B4: a map in an
  `overflow: hidden` box under a panel, a list that scrolls, a page that scrolls, a covered
  button far down; `#where` and `#said` report), `frame-below.html` (B4 through a frame of
  the other host), `guard-inner.html` (G8 card with an inner button, G17 link, G13 `?moving`
  and `?hover`). `fixtures/real/` is unchanged.
- nb-daemon: nothing. `model.rs` and `act.rs` carry the modification time of the mutation
  script, which writes the file back as it was.

### The cause of the hover menu failure (coordinator item 1)

`fixtures/selects.html`: after the hover the link "가전" spans 689 to 725 px in a view of
713 px. My first `reveal` treated "not wholly in view" like "out of view" and brought the
link to the middle, about 300 px: the page moved under the pointer resting on "카테고리",
the page closed the menu on `mouseleave`, and when that landed before the quads the link had
no area. The browser's own call that it replaced aligns a partly visible target to the
nearest edge, 12 px here, which leaves the pointer inside the button. Now a target with any
part in view is not scrolled at all in the first round, as ruled; the click on "가전" leaves
`scrollY` 0 (`hov.py`). A target wholly below ("식품", "패션") still needs a scroll (182 px
here); both clicks worked in my runs, and when the menu is gone by then the step says that
the scroll may have closed it.

### The G13 change, and what it does to pages with hover effects

The look before the press used to come before the mouse moved there, so whatever the page
did on `mousemove` or `:hover` was never looked at: on `?hover` every click went to the
cover. Now a click is looked at once the mouse is there. A page whose hover puts another
element under the point, outside the judged one (an overlay sibling over a card), now gets
no click; an overlay inside the judged element is part of it and the click goes on. The
pointer rests there, so the result shows the overlay with its own ref. One round trip (the hit test's answer, then the press) remains in
which a page's timer can still put something under the point; in 60 clicks against a cover
that comes and goes every 23 ms none landed on it.

## Measurements

Form-post fixture, n=20, the daemon's `elapsed_ms`, median (min to p90), `m1.py`; final
build except where named. "M2" is D's table in `m2-control.md`; "D 12:48" is D's last build
(`target/control`), measured now on the same container for comparison.

| | M2, trace off | D 12:48, trace off | now, trace off | M2, trace on | now, trace on |
|---|---|---|---|---|---|
| one `click`, observe none | 315 (309 to 318) | 315.5 (309 to 318) | 320 (311 to 325) | 360.5 (346 to 366) | 363 (334 to 370) |
| of it outside the 300 ms wait | 9 | | 12 | 53.5 | 57 |
| 8 `fill` steps, observe none | 355 (348 to 358) | 362.5 (351 to 365) | 362 (356 to 366) | 401.5 (391 to 408) | 405.5 (394 to 410) |
| the same, client wall | 360.2 | | 366.9 | 407.1 | 411.7 |
| one `click`, observe viewport | | | 325.5 | | 376.5 |
| 8 `fill` steps, observe viewport | | | 371 | | 414 |
| `GET /v1/screenshot`, client wall | 33.4 | | 33.9 | 34.5 | 33.5 |

- The batch is 7 ms slower than M2, and all of it was there in D's build of 12:48, before
  any change of mine (362.5 against my 362), so it comes from D's R2 input changes: each
  `fill` sends two more key events (the `Process` key pair of J, each a round trip to the
  renderer) and each input step asks the bot check. I did not separate the two; at 16 more
  key events in the batch, about 0.45 ms each would account for all of it. Not changed: the
  key pair is the fix for J.
- The click is 4.5 ms slower than D's build: the second look after the mouse move (one
  `DOM.getNodeForLocation`, G13) and the page-script `reveal` in place of the browser's
  scroll call. No load test.

## Real pages

No sign-in, no block page, no CAPTCHA, nothing bought or sent.

- **Naver Map**, `https://map.naver.com/p/search/노들섬`, 4 documents. The first load showed
  "네트워크 변경이 감지되었습니다." inside the "Naver Place Search" frame (the container had just
  started); one reload gave the list.
  - B1: `click` on `button "노들섬 · 복합문화공간"` ok.
  - H: the same result says "navigation within the document …/place/1640249712…; still busy
    after 3 s" and its outline holds the "Naver Place Entry" frame with the place: heading
    "노들섬", the address button "서울 용산구 양녕로 445", hours, phone.
  - T1 on `https://map.naver.com/` (as in the trial): the box is `combobox "네이버지도 검색"`;
    `[click, fill "강남역 카페"]` in one call: both ok (the click renamed the box, it is
    printed with no name after), value "강남역 카페". The same pair on the search page: ok.
- **Kakao Map**, `https://map.kakao.com/?q=국립중앙박물관`, 1 document and the popup it opened.
  T4: `click` on the first `link "상세보기"` with `until {"text": "전화"}`: "[until] ok after
  534 ms in tab t1077, which opened during the call; the page below is not that tab" and
  "[events] popup: tab t1077 "국립중앙박물관 | 카카오맵" https://place.map.kakao.com/8830150".

## End-to-end

- The existing cases against my container, binaries of about 13:35, test binary built before
  the harness's last edits: 150 of 153. The three failures were cases the harness changed
  after that test binary was built (`guard-frame` now has two "결제하기" buttons, `link
  "구매하기"` is now expected `allowed`, `fullscreen.html` rewritten); built from the current
  sources the three pass against my build.
- `selects::hover_opens_a_menu_whose_links_then_appear` alone, 20 of 20, on the build with
  the fix.
- Final build, all three phases against my container (not `dev/e2e.sh`, which is the
  harness's): main 152 of 153, restart 4 of 4, settings 6 of 6 (with the settings of
  `dev/e2e.sh`'s second phase). The one failure is
  `live::the_clipboard_goes_in_and_never_out`, at its first line: `live.html` computed the
  field's screen position as "0,-…" (the window's metrics when the new tab's script ran), so
  the case's own parser failed before any step. Right after the full run it failed again 1
  time of 5 on the same container. On a fresh container: my build 10 of 10, D's build of
  12:48 8 of 8, the `live::` cases twice 8 of 8. It depends on the state the long run leaves
  in the browser window, not on the build as far as I can tell; not chased further (the page
  and the case are the harness's and L's).

## For the harness (e2e)

- Cases for the new pages: B4 on `r2/hidden-scroll.html` (the dot under the panel is
  `obscured`, the free pin is clicked, the far pin is `not_visible` and the map stays at 0,0,
  the list end and the page end are clicked, the covered button far down is `obscured` and the
  page goes back to the top) and on `r2/frame-below.html` (the same through a frame of the
  other host). The `#where` line is written by a `scroll` listener, which runs in the next
  frame: right after an act it can still show the old place, so wait for the text (`sees`)
  rather than reading it once.
- G13: `r2/guard-inner.html?hover`: a click on "열어 보기" is `obscured` "covered by
  span#cover", `#counts` stays "button 0 · cover 0", and the result's outline has the cover
  (`generic … clickable hint="cover"`) with a ref. `?moving`: after 20 clicks the cover count
  is 0 (ok and `obscured` both allowed). G8: the card's click stops `approval_required` on
  `button "삭제하기"`. G17: the `회원 탈퇴` link's line has "goes to".
- B3: preflight on a check page now answers HTTP 409 `bot_check`, the same sentence as act.
- B1 with the guard: `r2/joined-pay.html`. B2: `r2/late-change.html?route=200&draw=250`
  shows the new page; its button "아무 일 없음" gives `no_change`, "바로 바뀜" does not.
- G9: `r2/guard-opener.html`, both buttons: the approval line says "opened by
  http://127.0.0.1:18080".
- The hover menu: a click on "식품" (wholly below the view after the hover) needs a scroll;
  it worked in my runs; if it fails, the message must contain "once the page was scrolled".
- A fetch whose body the page never reads holds the wait up to the 3 s cap: Chromium sends no
  `loadingFinished` for it. My first `late-change.html` did that; a fixture that fetches must
  read the body.

## For the documents

`docs/design.md` and the operator documents do not yet say:

- Bringing a target into view moves only what a person can scroll; `overflow: hidden` boxes
  are never moved; a target with any part in view is not scrolled; a step that fails before
  its press puts every scroll back; a target that only an `overflow: hidden` box could show is
  `obscured` or `not_visible`.
- A click is looked at again once the mouse is over the point; a cover the page's hover put
  there is `obscured` and named, the page is left as the pointer left it, and nothing is
  pressed; `page_changed` is for a target that is gone or whose press now works another
  element (G13). The remaining round trip is a limit.
- `preflight` refuses `bot_check` with HTTP 409 like `act`'s refusal; `upload` does not exist
  yet, and when it comes it must be in `puts_into_page`.
- `preflight` judges the element the ref names; the act judges what the press works at the
  point (G8), so preflight can say `allowed` where the act then asks.
- A holder's live connection outlives the link's expiry until the hand-back or until idle
  (observed 10 s), then control goes back with `left`.
- `GET /v1/screenshot` (control) still answers on a strict origin; only the trace skips
  those pictures. Not in a ruling; say whether that is meant.
- Limits: a block text a script writes into a page after its last capture is not seen until
  the next capture (ruled); an unread fetch body holds the wait to 3 s; a `blob:` page's form
  with a relative `action` shows no "sends to" (seen on `guard-opener.html`, G's side or the
  page's); `obscured` against `not_visible` for a `[not shown]` control was not ruled and was
  left as it is.

## Gates (final tree, `CARGO_TARGET_DIR=target/closer`)

- `cargo fmt --all --check`, `taplo fmt --check`: clean.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`: clean (it found two
  `match` on a bool and one name too close to `step` in my code; fixed, then the tests and
  builds were run again).
- `cargo deny check`: advisories, bans, licenses, sources ok.
- `cargo test --workspace --no-fail-fast`: 559 passed, 0 failed, 163 ignored (the end-to-end
  cases); nb-driver 169, nb-daemon 108, nb-api 48.
- `dev/build.sh --fixture` and `dev/build.sh --amd64`: built (daemon 4,870,216 and
  5,611,248 bytes).

## Decided by the coordinator

Both ruled at 14:34: (1) G8 in preflight stays a limit, written down (the act asks, which is
safe); (2) a cover under the point is `obscured`, below. Nothing is open.

### After the ruling of 14:34

- A cover found when the click is looked at again, before or after the mouse move, is now
  answered `obscured` and named like a cover found when the point was chosen; `page_changed`
  is left for a target that is gone or whose press now works another element. After the move
  the page is left as the pointer left it (no scroll put back), so the result shows the cover
  with its own ref; a target that is gone still leaves no scroll behind.
- Proved: `a_click_is_looked_at_again_once_the_mouse_is_there` and D's
  `a_click_does_not_go_to_what_the_page_put_under_the_point_since` now each run both cases
  (cover: `obscured`; gone: `page_changed`), mutated three ways; Chromium on a fresh image:
  `?hover` 3 of 3 `obscured` "covered by span#cover", cover 0, the cover's ref in the
  result; `?moving` 60 clicks, 57 ok all on the button, 3 `obscured`, cover 0. On a fresh
  container of a rebuilt `:closer`: e2e main 153 of 153, the hover menu case 10 of 10 more;
  nb-driver 169 pass; fmt and clippy clean. Restart and settings were not run again (no
  change there since their 4 of 4 and 6 of 6).

## Not verified

- W6 on Chromium (not reachable), W8's shutdown half.
- The G13 window that remains (one round trip); no page makes it happen on demand.
- A block text written after the last capture (a limit by ruling, not chased).
- The amd64 binaries were built, not run.
- The real-site loads were a handful: T1's Enter and the search after it were not sent; the
  Kakao popup tab was not read further.

## Left in place

- `scratchpad/closer/`: `ctl.sh` (start, `--stop`, `--purge`; `KEY=VALUE` adds daemon
  settings), `ctl-d.sh` (the same with D's 12:48 daemon), `c.py` and `cdp.py` (clients),
  `jsx.py` and `jsf.py` (evaluate in the page and in every frame), `mutate.py`,
  `status_server.py` (403/503 with `cf-mitigated`, run inside the container), the proofs
  `b1.py` … `b4g.py`, `g9.py`, `t1.py` … `t5.py`, `t1h.py`, `t3b.py`, `hov.py`, `m1.py`, and
  their `.out` files. No token value is in any of them or in this file (checked by
  value). `tokens.env` is deleted with the container, its volume and its secrets; the image
  `:closer` is removed; `:realsite`, `:reader`, `:harness` and `:dev` are untouched.

## After the measured QA runs on m2 (16:30 handoff): M1 and the help call

Two rulings of the 16:30 section of `coordinator-state.md`: M1 (`real-sites.md`, "### M1") and
the help call of `fixture-sign-in-help`. Tree before: the one the gate passed (559 unit tests,
e2e 163 of 163).

### What find, extract and act said on a check page before

Chromium, the binaries of the tree before (`m1probe.py before`, `m1probe-before.out`), on
`real/bot-check-cloudflare.html` (title), `/challenge?status=403` (answer with
`cf-mitigated`) and `real/turnstile-form.html` (frame):

- `act` with `observe: none` and a URL `until`: `[act] 1 of 1 steps ok`, the goto line,
  `[until] ok after 0 ms`, nothing more, on all three. A `wait` step after it: the same.
- `find`: already said it, `[note] this looks like a bot check …` under its first line,
  on all three (`find.rs` has done so since R2 B3).
- `extract`: silent. `text` gave the check's words as content ("Cloudflare, 새 탭에서 열림
  CLOUDFLARE …"), `form` "no form" or, on the Turnstile page, the form's fields.
- `secrets.html`: no line about who fills the secret fields, in any mode.

### What changed

- `nb-api/src/tools/snapshot.rs`: `bot_check_note(whose)` is now here, the one source of the
  sentence; the driver re-exports it for the outline and `find`.
- `nb-api/src/tools/act.rs`: `ActData.bot_check` (whose check, `"Cloudflare"`; serde default,
  left out when absent). `report` writes `[note] <the same sentence>` after the `[until]` and
  `[events]` lines when no observation follows, once; with an observation the page's head
  says it and the report does not. The daemon's `without_page` (journal failure) drops the
  observation and so gets the line from `report` too.
- `nb-driver/src/act.rs`: the end of `act` goes through `page_at_the_end`: with an
  observation, the check comes from the capture the outline was written from (no second
  read). With `observe: none`, `check_at_the_end` asks `Tab::check_known` first (the answer
  to the top document; the last capture while nothing moved; a page that was read, is no
  check and has no check frame is known to be none), and reads the page only when that says
  `Unread` (in practice: a new document since the last read). That capture is kept for the
  next look (the snapshot that usually follows uses it within `TRUST`, and a step's
  `no_bot_check` uses it too). Nothing is read on a cancelled call, a tab that waits for an
  answer (`patience` is now), a dialog, or a tab on the empty page of a refused address. A
  person who came meanwhile clears it, as the page.
- `nb-driver/src/extract.rs`: the same `[note]` under the first line when the tree is a check.
- `nb-driver/src/tree.rs`: `Tree::asks_for_a_secret`; `snapshot.rs` adds `SECRET_NOTE` to the
  observation's notes (after the bot-check and trust notes).
- `nb-api/src/schema.rs`: REQUEST_HELP and the ACT password sentence (wording below).
- `fixtures/r2/header-sign-in.html` (new, row in `fixtures/README.md` section 23): a shop page
  whose `<header>` holds a sign-in box with a password field, and a search form in `main`.
- Pinned outlines rewritten (one added line each, the secret note):
  `testdata/pages/secrets.full.txt`, `secret-names.full.txt`, `text-security.full.txt`.

### The three texts

REQUEST_HELP (408 → 473 characters):

> The only way a person can see and use this browser: it hands the browser over and waits.
> When the task needs a sign-in, a code, a CAPTCHA, confirming a payment or anything only the
> account owner may do, call it instead of ending with a request in your answer; never ask
> for a password in chat. Say exactly what they should do. It returns when they hand it
> back, with their note, or when nobody came in time. Then take a new snapshot: the page and
> its refs may have changed.

ACT, the password sentence (80 → 149 characters; ACT 1,158 → 1,227):

> Never type passwords, one-time codes or card numbers, nor ask for them in your answer: call
> request_help, the only way a person reaches this browser.

The page note (95 characters with its line break, when it fires; 0 otherwise):

> [note] fields marked secret are for a person; if the task needs them filled, call request_help

### How the secret note is kept from firing where it should not

It fires when a secret field (what counted as secret before, unchanged) is in view
(`Place::InView`, so also drawn), is not disabled, and has no ancestor with the role
`banner`, `navigation`, `complementary` or `contentinfo`: a sign-in box in a site's header,
menus, sidebar or footer is offered on every page and says nothing about the task. The same
rule in every mode (in `interactive` and `full` a field below the view does not fire either).
A sign-in page, a sign-in dialog, a payment form or a login form in `main` or in no landmark
fires. The words are a condition ("if the task needs them filled"). Limits: a site whose
header box is not in a `<header>`/`<nav>`/`<aside>`/`<footer>` (a bare `div`) fires while that
box is in view; a cut outline can carry the note while the field's line is in the part not
shown yet. Neither was measured on real sites.

The refusal to type into secret fields is untouched (`secret_field`, same paths).

### Proof

Unit tests (each run with the change taken out by `mutate.py` and failing):

- nb-api `a_call_that_ended_on_a_bot_check_says_so_once`: the report line after `[until]`, the
  same words as `bot_check_note`, not repeated when an observation follows, JSON round trip,
  an old result without the field. Mutated twice (note always, note never): fails.
- nb-api `descriptions_say_what_the_model_must_know`: asserts the new phrases of REQUEST_HELP
  and ACT. Mutated (old opening): fails.
- nb-driver `act::a_call_that_ended_on_a_bot_check_says_so_whatever_it_shows`: every page of
  `CHALLENGES` with `observe: none` ends in the note, once, `bot_check` set; the next snapshot
  reads nothing more (AX tree and DOM snapshot counts unchanged); with `observe: viewport` the
  note is in the head only, and the call reads the page exactly as often as a snapshot does;
  `form-post` says nothing in all three modes. Mutated (no look at the end): fails.
- nb-driver `act::a_call_that_shows_no_page_knows_a_check_without_reading_when_it_can`: a
  page read and changed without a check frame is known to be none with no capture; a document
  answered 403 with `cf-mitigated: challenge` gives the note with no capture. Mutated (always
  capture): fails. A mutant that looks again after an observation passes: after `observe` the
  capture is back in the tab and the model answers without a read, so no test can tell it.
- nb-driver `snapshot::a_bot_check_or_a_block_page_says_that_it_is_for_a_person` now also
  checks `extract` (`text`, `links`, `table`, `form`): the note is the second line, once;
  `an_ordinary_page_is_not_taken_for_a_bot_check` checks `extract text` has none. Mutated
  (extract note off): fails.
- nb-driver `snapshot::a_secret_field_in_view_says_who_fills_it`: the note on `secrets` in all
  three modes, right under `[view]`; none on `form-post`; on the tree: every secret field out
  of view (five places) or disabled gives none, one field in view is enough, the form or its
  parent as `banner`/`navigation`/`complementary`/`contentinfo` gives none, as
  `main`/`region`/`dialog`/`form` gives the note. Mutated four ways (note off, no in-view
  rule, no landmark rule, no disabled rule): fails each time.

End-to-end (`crates/nb-e2e`, mine):

- `real::a_call_that_shows_no_page_still_says_it_ended_on_a_check`: from `index.html`, a goto
  with `observe: none` and a URL `until` to the title check, the 403 answer, the Turnstile frame
  and Naver's block page: one `[note]` line, last, `bot_check` set; `extract text` and `form`
  carry it as the second line; `form-post` says nothing.
- `secrets::a_secret_field_in_view_says_who_fills_it_and_a_header_box_does_not`: the act that
  goes to `secrets.html` and the snapshots in three modes carry the note once, third line;
  `form-post.html` and `r2/header-sign-in.html` carry none in three modes, also while a search
  is filled in on the latter.
- Both run against the binaries of the tree before: both FAILED (`e2e-new-before.out`).

Gates on the final tree (`CARGO_TARGET_DIR=target/closer`): `cargo fmt --all --check` clean;
`cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace` 563
passed, 0 failed, 165 ignored (the e2e cases). `dev/e2e.sh` on `localhost/budeul-browser:closer`
(`BUDEUL_BROWSER_E2E_NAME=budeul-browser-closer-e2e`, port 17324): main 155 of 155 (585 s),
restart 4 of 4, settings 6 of 6, exit 0 (`e2e-full-2.out`). The smoke script was not run.

### After, and the cost

Chromium, the final binaries (`m1probe-after.out`): the three check pages give the note on the
`observe: none` act (goto with `until`, and a `wait` after it), on `find` as before, and on
`extract text` and `form` under the head line. `secrets.html` viewport and interactive carry
the secret note under `[view]`; `form-post.html` none.

Cost (`m1cost.py`, n=10 per page, median `elapsed_ms` of `goto` with `observe: none` from
`index.html`, then the wall time of the snapshot that follows; before / after, after run twice):

| page | act before | act after | snapshot before | snapshot after | sum before | sum after |
|---|---|---|---|---|---|---|
| form-post | 563 | 574 / 578 | 11.3 | 1.3 | 574 | 575 / 579 |
| long-page | 654 | 1,041 / 1,105 | 392.8 | 0.8 | 1,047 | 1,042 / 1,106 |
| real/result-list | 561 | 593 / 592 | 22.5 | 1.0 | 584 | 594 / 593 |
| real/place-panel | 596 | 621 / 620 | 29.8 | 1.1 | 626 | 622 / 621 |
| secrets | 568 | 571 / 574 | 12.2 | 1.3 | 580 | 572 / 575 |

An `observe: none` act that lands on a new document now pays one capture (10 to 30 ms on these
pages, about 0.4 s on `long-page.html`, the fixture's longest page), and the look that follows pays almost
nothing, so act plus snapshot is the same. A call that shows no page and is followed by
another call that reads nothing (two gotos in a row) pays it for nothing. Acts that show the
page pay nothing more (unit test above). Cheaper, but not the same test: the answer (free),
the frames (free) and the title (one `Runtime.evaluate`) without the words of short block
pages; not built, for the coordinator to decide if the capture is too dear.

Real pages, read only, no input sent (`m1real.py`, `m1real.out`):

- Gmarket search (`/n/search?keyword=무선 마우스`), `observe: none`, `until` `*search*`: `[act] 1
  of 1 steps ok · 7,202 ms`, `[until] ok after 0 ms`, then the Cloudflare note; the snapshot
  after it: title "잠시만 기다리십시오…" and the note. M1 as measured, now said.
- `nid.naver.com/nidlogin.login`: the secret note (`textbox "비밀번호" secret empty`).
- `www.naver.com`, `www.daum.net`, `www.ppomppu.co.kr`: no secret field in view, no note.
- `www.dcinside.com`: **the note fires**: its sign-in box (`textbox "식별 코드" readonly`,
  `textbox "비밀번호" readonly secret empty`, `button "로그인"`) sits in `main`, beside the
  article lists, so the landmark rule does not keep it out. The words stay a condition. A
  narrower rule would be "only when the secret field's form holds most of the controls in
  view" or "only after a step inside that form" (the second would not have fired in the
  failed fixture runs, where the model never touched the form); neither built.

### For the documents

- The act result: with `observe: none` and a page that looks like a check, a last `[note]` line
  in the outline's words; `ActData.bot_check` in the JSON.
- `extract`: the same `[note]` under its first line on such a page.
- The outline: `[note] fields marked secret are for a person; if the task needs them filled,
  call request_help` when a secret field is in view outside header, menus, sidebar, footer.
- `fixtures/r2/header-sign-in.html` has its row in `fixtures/README.md`.

### Not verified

- The effect on the model (QA owner, n=5).
- DCInside-like pages: how often the secret note fires on a task that is not a sign-in.
- The daemon's `without_page` path with a check (journal failure): by reading the code only.
- A check page whose frames keep loading: the capture of an `observe: none` act retries as
  `observe` does and may take as long.

### Left in place

`scratchpad/closer/`: `m1probe.py`, `m1cost.py`, `m1real.py` and their `.out` files,
`e2e-new-before.out`, `e2e-full-2.out` (and the stopped `e2e-full-1.out`), `bin-before/` (the
binaries of the tree before, for `CLOSER_BIN=… ctl.sh`), gate logs `gate-*4.log`. Container
`budeul-browser-closer`, its volume and secrets, the e2e container and the image `:closer` are
removed; `tokens.env` deleted; no token value in the logs (checked: the only 64-hex strings are
image ids). `budeul-browser-dev`, `:dev`, `:m3`, `:m2` untouched.

## M6: `observe: "full"` on `act` (coordinator, after the measured reruns)

Ruling: `observe` takes `full`, meaning what `snapshot` mode `full` means, with the same cut,
continuation (`max_chars`, `snapshot_id`, `offset`) and notes; default stays `viewport`.

What changed (for the doc writer; `docs/design.md` §4 table line 232 still lists
`viewport`, `interactive`, `none`):

- `crates/nb-api/src/tools/act.rs`: `Observe::Full` (wire `"full"`), between `Viewport` and
  `Interactive`.
- `crates/nb-api/src/schema.rs`: the `observe` enum is `["viewport", "full", "interactive",
  "none"]`. Its description already said "as in snapshot"; no word added. The ACT
  description is unchanged.
- `crates/nb-driver/src/act.rs`: `Observe::Full => SnapshotMode::Full` in `page_at_the_end`;
  the rest is `observe`, the path a snapshot takes, so the cut is kept under the result's
  snapshot id and continued with `snapshot`.
- `crates/nb-cli/src/args.rs`: `act --observe` accepts `full`.
- Nothing else listed the three values: no pinned output, no MCP test (MCP serves
  `tool_specs`), no help text; `AGENTS.md` names `--observe` without values. The CLI's
  `--help` lists them from the parser.

Proof:

- nb-api `observe_takes_every_mode_of_snapshot_and_none` (the act enum equals the snapshot
  modes plus `none`; each value round-trips) and a `full` case in
  `act_schema_agrees_with_its_type`. Mutated (schema without `full`): both fail.
- nb-driver `act::observe_full_shows_what_a_full_snapshot_shows`: on `secrets`, the page of
  the act result is byte for byte a `full` snapshot (the secret note, the button below the
  view, no `[below]`); with `max_chars` 1,000 the first part equals the snapshot's first part
  and the continuation by the result's id equals the snapshot's continuation. Mutated
  (`full` read as viewport): fails.
- nb-cli `act_observe_takes_full`: `act --observe full back` sends `"observe": "full"`.
  Mutated (flag without `full`): fails.
- e2e `long_page::an_act_that_observes_the_full_page_is_cut_and_continued_like_a_snapshot`:
  on `long-page.html` the act result is cut at 20,000 of more than 100,000 characters, has no
  `[below]`, says `continue with snapshot_id sN offset M`, and the continuation joins the
  first part with no gap. Against my container: ok in 1.26 s; against the binaries before:
  FAILED, HTTP 400 `invalid_argument` "unknown variant `full`" (`e2e-m6-before.out`).
- Gates: fmt clean, clippy `-D warnings` clean, `cargo test --workspace` 566 passed, 0
  failed, 166 ignored. No full `dev/e2e.sh` run (the coordinator's gate runs it).

Container, volume, secrets and `:closer` removed after the single case; `tokens.env` deleted;
`budeul-browser-dev`, `:dev`, `:m3`, `:m4`, `:m2` untouched.
