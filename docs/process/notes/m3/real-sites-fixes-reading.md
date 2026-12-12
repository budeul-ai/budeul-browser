# Real-site fixes, reading side (reader fixer)

2026-12-04, 11:30-12:50 KST. Items A, C with T2, N, H, D, I, G, P, F, L, R, T3, the find half
of 4, and K, from `docs/process/notes/m3/real-sites.md`, under the rulings of `coordinator-state.md`
("11:27", "Handoff to the reader fixer").

Changed in `crates/nb-driver/src`: `tree.rs`, `render.rs`, `find.rs`, `extract.rs`,
`snapshot.rs` (`roles.rs` not touched). New pages under `fixtures/real/`, new recordings and
pinned outputs under `crates/nb-driver/testdata/pages/`. Nothing else was edited. No commit, no
staging.

In short:

- Fixed in my files: A, C/T2, D, I, P, L, R, T3, the find half of 4. G was already gone and is
  pinned now. K is not a product bug.
- N: done as far as the outline can see it (titles, texts, frames). Two parts are not in my
  files (section 1.3).
- H: not fixable in my files. Cause, fixture and what is needed are in section 1.2.
- F: half. One button of the two has nothing in the page to name it.
- **Blocker that is not mine:** every click on an element whose name has a gap fails as
  `stale_ref` on the tree as it is now (section 1.1). Until that is fixed, nothing can be
  tried on Naver Map by acting. No e2e case clicks such an element today, so the suite does
  not show it (section 5).

Contents: 1 needed from the control builder (1.1 `stale_ref`, 1.2 H, 1.3 N, 1.4 a click that
scrolls the map); 2 what changed in the output, for everyone who reads it; 3 cause and fix per item; 4 sizes; 5 the end-to-end suite on this tree, and what the
harness and the tool descriptions have to follow; 6 not verified, and known limits; 7 the real
loads made; 8 checks run and what is left on the machine.

## 1. Needed from the control builder

### 1.1 Every click on an element with a spaced name fails as `stale_ref` (blocks Naver Map)

First seen 11:37, seen again 12:44 on binaries built 12:29 from the checkout (so with
`element.rs` as of 12:29). `:realsite` does not have it.

```
act goto http://127.0.0.1:18080/real/joined-names.html
snapshot                      ->  - button "노들섬 · 복합문화공간" [ref=e263]
act click e263
1 click e263 failed: stale_ref: e263 (button "노들섬 복합문화공간") is now something else: the page
  put something else in its place. ...
```

On Naver Map (11:37) the same answer came for `button "노들섬 복합문화공간"` (the button that
opens the place panel) and `button "운영 중 21시 0분에 운영 종료 펼쳐보기"` (the hours), with refs
from a snapshot taken just before.

Cause: `Seen::renamed` in `element.rs` (called by `Seen::replaces`; the file is being edited,
so no line numbers) compares `bound_name(&self.name)`, the browser's own name of the node from
`Accessibility.getPartialAXTree` (`노들섬복합문화공간`), with `binding.name`, the name the ref was
bound with, which is the outline's `Node.name`. Since the fix for run-together names (`spaced`
in `tree.rs`) `Node.name` has the gaps the page draws (`노들섬 복합문화공간`), so the two differ
for every element whose name got a gap, and the step stops before it acts.

What is needed in `element.rs`: compare the two names with white space left out of both, or do
not compare names for the same node (finding T1 is the same check from another side).

The same exact comparison stands a few lines below, where the name for the approval guard is
kept (`element.named = seen.filter(|seen| same_field || bound_name(&seen.name) ==
&*binding.name)`). Once `renamed` lets a spaced name through, that filter would drop the name,
and the guard would judge every element whose name has a gap without its name. It needs the
same comparison.

What I keep to on my side, so that this comparison can stay: **`Node.name` is the browser's
name of the node up to white space.** The marks between parts (section 2) are not in
`Node.name`; they are in a second field, `Node.shown`, that only the writers of text use.
Refs are bound with `Node.name` as before.

A test for it: `act click` on the first button of `fixtures/real/joined-names.html`, as an e2e
case (the recorded page `real-joined-names` has no `getPartialAXTree` answer, so the unit tests
cannot see it).

Small thing in the same place: the error names the element by the bound name
(`button "노들섬 복합문화공간"`), the outline by `Node::said()` (`"노들섬 · 복합문화공간"`). Both
are found by `find` and `until` (section 2), so it only looks different.

### 1.2 H: the result of a click shows the page before the route changed

Not in my files. `snapshot::observe` reads the page at the moment it is called; the page is
read too early.

Cause: on Naver Map a click on 길찾기 does nothing the wait counts for some hundred
milliseconds, then changes the address with `history.pushState`, and only then draws the new
panel. The wait ends after `QUIET` (300 ms, `settle.rs` 32) without activity, and
`Page.navigatedWithinDocument` (`model.rs` 1300-1319) sets `tab.moved` but does not call
`tab.stir`, so even a route change that arrives inside the window does not hold the wait
open.

Fixture: `fixtures/real/late-route.html`. The button changes the address 320 ms after the
click, with nothing on the page or the network before that, and draws the new panel 150 ms
later. On the build of 12:29:

```
act goto http://127.0.0.1:18080/real/late-route.html
act click <button "길찾기">
1 click e6945 ok -> settled after 304 ms
[browser] ... /real/late-route.html · "카페 검색 - 늦게 바뀌는 화면"
  - heading "카페 검색" [level=1]          <- the old page, the old address
snapshot (1 s later)
[browser] ... /real/late-route.html?directions=transit · "길찾기 - 늦게 바뀌는 화면"
  - heading "길찾기" [level=1]
```

What is needed (in `model.rs`, `settle.rs` or `steps.rs`; the choice is the control
builder's):

1. A navigation within the document of the top frame counts as activity (`tab.stir`).
2. Before the observation of an `act` result is made: if the tab was stirred after the wait
   ended (the capture takes time too), wait again, inside `QUIET_LIMIT`.
3. A decision for the coordinator: a click after which nothing at all happened in the first
   300 ms. The fixture is that case, and Naver Map was, as far as one click showed. Either such
   a click waits a second window before the result is made, at a cost of about 300 ms on every
   click that does nothing, or the result says "nothing changed yet" and the model takes a
   snapshot. Points 1 and 2 alone do not fix the fixture reliably: its route change comes
   about 20 ms after the wait has ended, and point 2 catches it only when the capture is still
   running then.

Test: an e2e case on `late-route.html`: the result of `act click` on 길찾기 has
`heading "길찾기"` and `?directions=transit` in its address line. The page is not recorded for
the unit tests, since the fault is in the wait and a recording has no time.

### 1.3 N: the two parts that are not in the outline

1. **The status of the main document.** The ruling names "main document answered 403, 429 or
   503 with a challenge marker". The outline does not see answers. Needed: the model of the tab
   keeps, for the top document, the status and whether the answer had `cf-mitigated: challenge`
   (Cloudflare's header on a challenge), and hands both to `tree::build` or sets
   `Tree::page_check` itself. The place for the rule is the table `tree::CHALLENGES`; a row
   kind `Mark::Status` is the natural addition. Today a Cloudflare challenge is known by its
   title in two languages, which misses every other language.
2. **Steps on a bot check.** The outline gives no ref inside a check frame, and none at all on
   a page that is a check by its title or words. Two steps need no ref and can still reach
   the check: `press` (Tab until the checkbox has the focus, then Space) and `type` into what
   has the focus. Needed, in the steps or in nb-guard: while `Tree::check()` says the tab
   shows a check, `press` and `type` are refused with a text that says the same as the note
   (it is for a person; call `request_help`). `Tree::check()` is there for that. A step with a
   ref from an older snapshot, issued before the check came into view, is the third way; the
   same refusal covers it if it is asked for every step and not only for these two.

### 1.4 A click on a marker nobody can see scrolls the map and leaves it scrolled

Found at 12:48 while checking the find half of 4 on `fixtures/real/place-panel.html`, on the
build of 12:29. Not in my files.

The page has a map in a box with `overflow: hidden` whose content is far larger than the box
(tiles and signs placed all around, as on Naver Map), panels drawn over its left part, and
markers of two kinds: pins (a picture and a text) and dots (an element of no size that holds
only a label for screen readers; the outline now writes these `[not shown]`).

```
act goto http://127.0.0.1:18080/real/place-panel.html
                                     #map.scrollLeft 0; the dot is at 1073,300, inside the window
act click <generic "노들섬마켓뜰" ... [not shown]>
1 click e730 failed: obscured: e730 (generic "노들섬마켓뜰") is covered by img. ...
                                     #map.scrollLeft 402; the dot is at 671,300, under the panel
act click <the pin that holds text "노들서가">     (free and clickable before: `click ... ok`)
1 click e71 failed: obscured: e71 (generic) is covered by tab "전시" (e191). ...
```

Three things in it:

1. The step scrolled a box that does not scroll for a person (`overflow: hidden`) to bring to
   the middle a point that was already inside the window. On a real map that moves the map
   under its panels and away from the map's own idea of where it is.
2. The step failed and left the box scrolled, so the next click, on a pin that was free, fails
   too.
3. The code is `obscured` where the outline says `[not shown]`. For the skip link and the
   button without a size of `states.html` it is `not_visible`
   (`states::controls_that_cannot_be_seen_are_not_visible` passes). One answer for all three
   would be `not_visible`, before anything is scrolled.

A pin clicked first, on a fresh load, is fine: `click ... ok`, nothing scrolled.

## 2. What changed in the output (for the harness, the QA owner, the tool descriptions)

- **` · ` inside a name** marks where the page draws a name in parts that have no white space
  between them in its source: `button "모래내 커피로스터스 역삼점 · 간편결제 · 주문 · 배달 · 쿠폰 ·
  카페,디저트"`. `find` and `until` take a text with or without the marks (`Needle::new` drops
  the mark). A name is written with the marks everywhere a name is written.
- **`options=N`** on the line of a native select that is closed; its options are no longer
  lines of a snapshot. `extract form` lists them under the select, and `find` finds an option
  and names the select: `- option "일본" · in combobox "환율을 계산할 국가를 선택" [ref=e1]`. The
  `select` step needs no option line.
- **`[not shown]`** at the end of the line of a control the page draws nothing of (no box for
  it or for anything in it, or only the one-pixel box of a label for screen readers) in the
  `full` and `interactive` modes. Such a control is not a line of the `viewport` mode. `find`
  says `· not shown`. `act` refuses a click on them (as `not_visible` or, today, `obscured`:
  section 1.4).
- **`ad`** as a state of a `listitem` or `article` that says of itself that it is an
  advertisement: `- listitem ad`.
- **A bot check**: one line after the head,
  `[note] this looks like a bot check or a block page (Cloudflare); it is for a person, not for
  you: do not try to pass it, call request_help`, in every observation and in the result of
  `find`. The frame of a check is `iframe "..." [bot check: for a person]`; nothing in it has a
  ref. On a page that is a check by its title or words, nothing has a ref.
- **`find` and text**: a match that is a run of text or an option has no ref of its own; the
  line names the element that holds it, as a snapshot names it:
  `- text "전화번호 · 02-749-4500" · in main [ref=e1] · in iframe "장소 정보" · in view`. Where no
  heading stands over a match, the line says `in item N of M`.
- **`extract text`** has what buttons, tabs, menu items and links say. Values of fields stay
  out, as before.
- **Hints** taken from an address or an id are words: `hint="heart"`, not
  `hint="heart.svg"`; a file name or a generated id (three or more digits, or a colon) is no
  hint, and the control then has none. A hint that is text of the page next to the control is
  as before.
- **`interactive` mode**: no line for an image without a name and without a hint; a list item
  without a name of its own gets no made-up name.

nb-api did not change. One thing it cannot say: `FindMatch` has one target, and for a text
match that target is the holder's ref; only the text line says so. If a client needs it in the
JSON, `FindMatch` needs a field (`holder: bool` or the like).

## 3. Cause and fix per item

Recordings are in `crates/nb-driver/testdata/pages/NAME.json`, pinned outputs beside them
(`NAME.KIND.txt`), tests in the file named. "Before" lines are from `:realsite` on the same
fixture page, "after" from my build.

### A (high): the viewport snapshot drops the labels and the phone line of the place panel

Cause: each row of the panel begins with a label only screen readers get, a text inside a box
of 1x1 px that clips it. `Tree::place` gave that text the box of its text run cut by the 1 px
box: nothing visible, so `Place::Clipped`, and the viewport mode leaves clipped text out. Where
the outline had joined the label to the text after it (`전화번호 02-749-4500`), the joined text
was placed by its first run, the label, and the phone number went with it.

Fix (`tree.rs`): `label_box` knows such a text (clipped by an element of at most 2x2 px). It is
placed where that box is, which is where the icon it describes is drawn, so it is in view when
its row is. A joined run takes the node of its first run that is drawn. Between a label and
its neighbour the name gets a mark or a space (`gap`).

```
before  (no line for 주소, 영업시간, 전화번호, 홈페이지, 편의)
after   - text "주소"
        - text "영업시간"
        - text "전화번호 · 02-749-4500"
        - text "홈페이지"
        - text "편의 · 남/녀 화장실 구분, 무선 인터넷, 주차"
```

Page `fixtures/real/place-panel.html` (frames `place/list.html`, `place/entry.html`), recording
`real-place-panel`. Test `snapshot::tests::a_label_for_screen_readers_is_in_view_where_its_row_is`;
pinned `real-place-panel.viewport`.

### C and T2 (high): `extract text` loses everything that sits in a button

Cause: `extract text` returned at every interactive node, so the address, the hours and the
homepage of the panel (each a button or a link) and every route of the directions page (each
route is a button) were not text.

Fix (`extract.rs`): a button, tab, menu item or link says its name (`Prose::control`,
`say_name`); what is inside it and already said by the name is not said again (`held`); a
control drawn below the one before starts a new line. Fields and their values stay out
(`FIELD | ATOMIC` return as before).

```
place panel, before: 293 chars, none of the facts.  after: 1,638 chars, with
  주소 서울 용산구 양녕로 445
  영업시간 운영 중 · 21시 0분에 운영 종료 · 펼쳐보기
  전화번호 · 02-749-4500 복사
  홈페이지 https://nodeul.org/ 블로그 인스타그램 유튜브 홈페이지 더보기
directions, before: 50 chars.  after: 853 chars, one line per route:
  - 최적 · 19분 · 오전 11:54 도착 · 1,550원 도보 4분 4호선 지하철 7분 도보 6분 ...
```

Pages `place-panel.html`, `directions.html`; recordings `real-place-panel`, `real-directions`.
Test `extract::tests::what_a_button_says_is_text_of_the_page`; pinned
`real-place-panel.extract-text`, `real-directions.extract-text`, `real-result-list.extract-text`.
Pinned files of older pages changed for the same reason: `checkout`, `form-post`,
`frame-nested`, `hostile-text`, `unnamed` (`.extract-text`).

### N (high): block pages and bot checks come back as a plain success

Fix (`tree.rs`, `snapshot.rs`, `render.rs`, `find.rs`): one table, `tree::CHALLENGES`, of what
is known, each row with whose check it is, how it is known and the recorded page that shows
it:

| whose | known by | page (`fixtures/real/`), recording `real-...` |
|---|---|---|
| Cloudflare | title `Just a moment...` | `bot-check-title.html` |
| Cloudflare | title `잠시만 기다리십시오…` | `bot-check-cloudflare.html` (built after the page Gmarket answered with) |
| Cloudflare | frame address has `/cdn-cgi/challenge-platform/` (Turnstile) | `turnstile-form.html` |
| reCAPTCHA | frame `/recaptcha/api2/anchor`, unless `size=invisible` | `recaptcha-checkbox.html` |
| reCAPTCHA | frame `/recaptcha/enterprise/anchor`, unless `size=invisible` | `recaptcha-enterprise.html` |
| reCAPTCHA | frame `/recaptcha/api2/bframe` (the picture question) | `recaptcha-challenge.html` |
| reCAPTCHA | frame `/recaptcha/enterprise/bframe` | `recaptcha-enterprise-challenge.html` |
| hCaptcha | frame `/static/hcaptcha.html`, unless `checkbox-invisible` | `hcaptcha.html` |
| Naver | words `접속이 일시적으로 제한되었습니다` on a short page | `block-page.html` |
| Naver | words `보안 확인을 완료해 주세요` on a short page | `captcha-question.html` |

A frame counts only while it is in view (`Tree::check`). Words count only on a page of at most
60 nodes (`SHORT_PAGE`), so an article that quotes them is none. When a row matches:

- the observation and the result of `find` carry the note of section 2, once;
- the frame's line ends `[bot check: for a person]` and nothing in the frame has a ref or is a
  match of `find`;
- on a page that is a check by its title or words, nothing has a ref and `find` matches
  nothing.

```
before  - iframe "Cloudflare 보안 챌린지가 포함된 위젯" [ref=e59]
            - alert [ref=e60] clickable hint="check"
              - checkbox "사람인지 확인하십시오" [ref=e61]
after   [note] this looks like a bot check or a block page (Cloudflare); it is for a person, ...
        - iframe "Cloudflare 보안 챌린지가 포함된 위젯" [bot check: for a person]
            - alert hint="check"
              - checkbox "사람인지 확인하십시오"
```

No false alarm: `recaptcha-badge.html` (the badge of an invisible reCAPTCHA, with its hidden
`bframe` parked off the page, as Google's script leaves it) and `about-blocks.html` (a long
page that quotes the Naver words and the Cloudflare title in its text) carry no note, and
neither does any other recorded page.

Tests: `snapshot::tests::a_bot_check_or_a_block_page_says_that_it_is_for_a_person` (runs over
the table: the note once, the frame line, no ref inside, nothing from `find`),
`snapshot::tests::an_ordinary_page_is_not_taken_for_a_bot_check` (every other recording),
`tree::tests::the_frame_of_a_bot_check_is_known_by_its_address`; pinned `<page>.viewport` for
the ten pages.

Not done, not in my files: section 1.3. Nothing was added that passes, solves or hides
anything.

### H (medium): the `act` result after a click that switches the panel shows the old panel

Not fixed. Section 1.2.

### D (medium): `find` returns an ancestor's ref, with a role the snapshot does not use for it

Cause: a text has no ref, so `find` wrote the ref of the nearest element that has one on the
line of the text itself, as if the text were that element, and placed the match by the label's
clipped box.

Fix (`find.rs`): a match that is held (a run of text, an option) is written as what it is,
without a ref of its own, and then names its holder as a snapshot does (`described`,
`Context::Node`).

```
before  - text "전화번호 02-749-4500" [ref=e7] · in iframe "장소 정보" · scrolled out of view
after   - text "전화번호 · 02-749-4500" · in main [ref=e1] · in iframe "장소 정보" · in view
```

Test `find::tests::a_run_of_text_says_which_element_it_is_in`; pinned
`real-place-panel.find-phone`.

### 4, the find half (medium): `find` calls a marker "in view" that `click` calls `not_visible`

Cause: two kinds of marker on the map. A pin with a picture and a text: `find` matched the text
and gave the pin's ref as the text's (`- text "노들섬" [ref=e16] · in view`). A dot with nothing
drawn but a label for screen readers: an element without a box took the place of its parent in
`Tree::place`, so the outline listed it as a control in view.

Fix: the text of a pin is `- text "노들서가" · in generic [ref=e3] · in view` (as D). A control
of which nothing is drawn (`tree::is_drawn`, decided when the tree is built, from the boxes of
the element and of everything in it in the DOM; boxes of hidden labels do not count) gets
`flag::UNDRAWN`: `Place::Unknown`, no line in the viewport mode, `[not shown]` in the other
modes, `· not shown` from `find`. On the build of 12:29 `act click` works on a pin (through the
ref `find` names) and refuses the controls marked `[not shown]`: the skip link and the button
without a size of `states.html` as `not_visible`, a dot of the map as `obscured`, after
scrolling the map (section 1.4).

```
before (viewport)  - generic "노들섬마켓뜰" [ref=e4115] clickable
after  (viewport)  (no line)
after  (full)      - generic "노들섬마켓뜰" [ref=e2] clickable [not shown]
```

Fields and options are excepted (an option of a closed select has no box and is fine). Test
`snapshot::tests::a_control_the_page_does_not_draw_is_not_in_view`; `states.full` changed (the
skip link and the button without a size now end `[not shown]`).

### I (medium): list item names fuse name, badges and category; "ad" is only a sibling button

Cause: the name of a place and its badges are separate elements with no white space between
them in the source, drawn with a gap. The name of the button ran them together or put single
spaces between them, and a list item without a name of its own was named with the text of all
its children.

Fix (`tree.rs`): `gap` decides from the boxes of two neighbouring runs whether nothing, a
space or a mark stands between them (a wide gap, or a gap with a change of text height, is a
mark; a new line is a mark); `mark_parts` writes the marks into `Node.shown`. A `listitem` or
`article` that holds something saying only `광고`, `AD`, `Ad`, `Sponsored`, `스폰서` or
`Promoted` gets `flag::AD`. `render.rs` writes `ad` as a state and gives a nameless item no
made-up name.

```
before  - listitem "모래내 커피로스터스 역삼점 간편결제 주문 배달 쿠폰 카페,디저트 직접 볶은 ... 영업 중 …"
          - button "영업 중별점 4.87리뷰2,351" [ref=e4133]
after   - listitem ad
          - button "모래내 커피로스터스 역삼점 · 간편결제 · 주문 · 배달 · 쿠폰 · 카페,디저트" [ref=...]
          - button "영업 중 · 별점 4.87 · 리뷰 2,351" [ref=...]
```

Tests `snapshot::tests::an_advertisement_is_marked_on_its_item_and_a_name_is_not_fused_with_its_badges`,
`tree::tests::the_parts_of_a_name_are_marked_without_changing_what_it_says`,
`tree::tests::a_text_is_found_with_or_without_the_marks_between_parts`. The control builder's
pinned `real-joined-names.full` and its test in `snapshot.rs` now have the marks
(`노들섬 · 복합문화공간`); I changed the expected lines of that test, nothing else in it.

### G (low): a long expanded button printed twice

Already gone on the current tree: the control builder's `spaced` made the name and the child
text equal, and an equal child is not written. Pinned on the opened hours of the place page
(`place-panel.html?hours=open`, recording `real-place-hours`); test
`snapshot::tests::an_opened_row_of_hours_is_written_once`.

### P (low): a collapsed `<select>` prints all its options

Fix (`tree.rs`, `render.rs`, `extract.rs`, `find.rs`): `Node.options` counts them; the line of
a select that is not expanded ends `options=N` and its options are not written
(`write_lines`); `extract form` writes them (`write_picked` with `options`); `find` matches an
option and names its select (`select_of`).

```
before  57 option lines on the page (full: 1,624 chars); find 일본 -> no match
after   - combobox "환율을 계산할 국가를 선택" [ref=e2] collapsed value="미국" options=30   (full: 720 chars)
        find 일본 -> - option "일본" · in combobox "환율을 계산할 국가를 선택" [ref=e1] · ...
```

Page `collapsed-selects.html`, recording `real-collapsed-selects`. Test
`snapshot::tests::a_closed_select_says_how_many_options_it_has_and_not_which`; pinned
`real-collapsed-selects.{full,extract-form,find-option}`; changed `selects.{full,extract-form}`
and `form-post.{viewport,interactive,act-goto,extract-form}`.

### F (low): icon buttons with no name and no hint

Half. The picture-only button of the panel now has `hint="photo"`: a word from its address,
through the new hint rules (R). The button on each list item holds an icon without a title and
an empty label for screen readers, and has no `aria-label`, no `title` and no address: there
is nothing in the page that names it, and it stays `- button [ref=eN]`. A name could only come
from looking at the picture.

### L (low): `find` places every Yes24 result "under heading 빠른분야찾기"

Cause: the heading before a match in document order was taken as the heading over it, also
when it belongs to a side column.

Fix (`find.rs`, `heads`): a heading counts for a match only when its box and the box of the
branch the match is in overlap across or down, or the match is its direct sibling, or boxes
are unknown. Without a heading the line says which item of its list the match is in
(`nth_item`).

```
before  - link "소년이 온다" [ref=e9] · under heading "빠른분야찾기" · in view
after   - link "소년이 온다" [ref=e1] · in item 1 of 6 · in view
        - link "소년이 온다" [ref=e5] · under heading "중고샵 (28)" · 1,234 px below   (unchanged, and right)
```

Page `result-list.html`, recording `real-result-list`. Test
`find::tests::a_heading_in_another_column_is_not_where_a_match_is`; pinned
`real-result-list.find-title`.

### R (low): hints carry file names and generated ids

Fix (`tree.rs`: `picture_name`, `page_name`, `words_of`, `is_generated`): a hint taken from an
address is the words of the file's stem (`heart.svg` -> `heart`, `booking_category_pc.png` ->
`booking category pc`); a stem or an id with three or more digits or with a colon is no hint
(`25388.png`, `input_search1796349529020`, `:r1:`). Ids an author wrote stay (`stat_gb`,
`_list_scroll_container`).

Tests `tree::tests::a_hint_is_a_word_and_never_a_file_name_or_a_generated_id`,
`snapshot::tests::no_hint_is_a_file_name_or_a_generated_id` (every recording); `unnamed.full`
changed (`hint="heart"`, `hint="share"`).

### T3 (medium): `interactive` mode: unnamed map images, list items named with all their children

Fix (`render.rs`, `write_interactive`): an `img` without a name and without a hint is not a
line of the interactive mode (it keeps its ref in the `full` mode, where the 60 signs of the
map fixture are still listed). A nameless `listitem` or `row` gets no name made of its
children. A nameless box that takes clicks says what it holds, shortly, skipping what has a
line of its own (`summary_of`): `generic "플레이스 노들섬 라이브하우스"`.

On the map fixture: `img [ref=...]` lines in the interactive mode 60 -> 0. On the recordings of
the two real Naver Map pages (scratch only): 82 -> 0. Test
`snapshot::tests::pictures_nobody_described_are_not_lines_of_the_interactive_mode`; pinned
`real-place-panel.interactive`.

### K (low, unverified by QA): a link named with replacement characters

Checked on one load of Yes24. The U+FFFD characters are in the page's own DOM: the `alt` of an
advertisement image holds them (text in another encoding pasted into a UTF-8 page). The
outline repeats what the browser has. Not a product bug; nothing changed.

## 4. Sizes, before and after

Characters of the output. Before is `:realsite` (6c21a5065b34), after is my build, both live on
the same fixture pages in the default window, `--max-chars 60000`. The recorded pages give the
same outlines as the live ones (compared line by line, refs aside).

| fixture page | viewport | full | interactive | `extract text` |
|---|---|---|---|---|
| Naver Map place panel (`place-panel.html`) | 5,329 -> 4,933 | 9,642 -> 9,114 | 8,990 -> 6,828 | 293 -> 1,638 |
| the same, hours opened (`?hours=open`) | 5,226 -> 4,673 | 9,957 -> 9,326 | 9,165 -> 7,040 | 293 -> 1,822 |
| Naver Map directions (`directions.html`) | 2,671 -> 2,612 | 4,492 -> 4,422 | 2,918 -> 2,910 | 50 -> 853 |
| Yes24 result list (`result-list.html`) | 2,899 -> 2,726 | 7,545 -> 7,212 | 6,368 -> 6,088 | 1,482 -> 1,589 |
| Naver search selects (`collapsed-selects.html`) | 1,624 -> 720 | 1,624 -> 720 | 488 -> 494 | 216 -> 216 |

The outlines got smaller although they gained the label lines (A): list items lost their
made-up names, the map's unnamed images left the interactive mode, the dots nobody can see
left the viewport mode, the options left all modes. `extract text` got larger because it now
has the facts (C, T2). `extract form` of the selects page went 344 -> 1,535 chars: it is now
where the options are.

On the recordings of the real pages (made 11:33-11:41, kept in my scratch directory only, not
in the repo): `extract text` of the directions page 2,407 chars with every route (QA measured
118 on `:realsite`), of the place page 1,672 chars with address, hours and phone.

## 5. The end-to-end suite on this tree, and who has to follow

`dev/e2e.sh --no-build` at 12:37, on my image `localhost/budeul-browser:reader` rebuilt at 12:36
from the binaries of 12:29 (the checkout as it was then: my changes and the fix round as far as
it had come), under my own names (`BUDEUL_BROWSER_E2E_NAME=budeul-browser-reader-e2e`, port
17333). Main phase 115 of 122, restart 4 of 4, settings 6 of 6.

One failure comes from my change, and the case has to follow:

- `unnamed::unnamed_controls_carry_hints_and_still_work` (`tests/e2e/unnamed.rs` 40 and 43)
  expects `hint="heart.svg"` and `hint="share.svg"`. Under ruling R the hints are
  `hint="heart"` and `hint="share"`.

Six failures are not from the reading side; I read each message and none is about an outline,
`find` or `extract`. For their owners:

- `dialogs::a_dialog_opened_on_mousedown_leaves_no_button_pressed`: the page counts
  `누름 1, 뗌 1, 클릭 0` after the dialog; the case waits for `클릭 1`.
- `help::a_client_that_hangs_up_withdraws_its_help_request`: no withdrawal event within 5 s.
- `trace::no_picture_is_taken_while_a_person_has_the_browser`: a picture list is `[]` where the
  case expects `["after.jpg"]`.
- `live::eight_live_connections_share_the_display_and_a_ninth_is_refused` (the live view
  answers 409 to the token), `live::live_tokens_expire_and_the_log_keeps_none`,
  `live::the_relay_closes_on_what_it_does_not_take` (the relay now takes the extended
  clipboard message the case expects to close on): the live fixer's changes, two of them
  announced in `coordinator-state.md` "12:31".

No e2e case reads the options of a closed select from a snapshot, a name that now has marks,
or a control that is now `[not shown]`, so nothing else moved.

Cases worth adding in harness part 3, on the pages of `fixtures/real/`:

- `place-panel.html`: the default snapshot has `text "전화번호 · 02-749-4500"`; `extract text`
  has `주소 서울 용산구 양녕로 445`; `find 02-749` names `main` in the frame `장소 정보`; the dot
  markers are not in the default snapshot. After 1.1: a click on
  `button "노들섬 · 복합문화공간"`.
- `bot-check-cloudflare.html`, `recaptcha-checkbox.html`, `block-page.html`: the note, and no
  ref in the frame or on the page. `recaptcha-badge.html`: no note. After 1.3: `press` and
  `type` refused.
- `collapsed-selects.html`: `options=30` on the select; `select` with an option name taken
  from `extract form`.
- `late-route.html` (H) and `joined-names.html` (1.1), as said in section 1.

Tool descriptions (nb-daemon, not mine) that may need new words: `snapshot` (the marks in
names, `options=N`, `[not shown]`, the bot-check note), `find` (a text match has no ref of its
own and names its holder; options are found), `extract` (`form` is where the options of a
select are; `text` includes what buttons and links say), `act select` (take the option's name
from `extract form` or `find`).

## 6. Not verified, and known limits

Not verified:

- None of the fixes was run against a live real site. They were run on recordings of the real
  pages (Naver Map place and directions, Naver search, Yes24) taken at 11:33-11:41 through the
  build without my changes, and on the fixtures. I did not load the sites again with the new
  build: the handful was used, and acting on Naver Map is not possible until 1.1 is fixed.
- N on real sites: only Gmarket's Cloudflare page was seen (once, nothing clicked, left at
  once). The English Cloudflare title, Naver's block page and question CAPTCHA, reCAPTCHA
  enterprise and hCaptcha are built from what I know of their structure, not from a load.
  Naver's two phrases in particular should be checked against a real block page when one is
  met; they are two rows of one table.
- H's timing on the real page: one click, not measured to the millisecond.
- That no ordinary page is taken for a check was tested on the 26 recorded pages only.
- amd64, and anything outside nb-driver. The workspace's tests outside nb-driver were not run
  by me except through the e2e suite (section 5).

Known limits:

- **A run of text that wraps.** The layout gives one box for a text node, the union of its
  lines. When the second of two runs wraps, the union begins at the left edge of the line and
  the gap between the two cannot be measured, so no mark or space is added. Seen in the
  fixture: `button "주간 인기 많은 메뉴모래내 라떼, 아메리카노, ..."`. Per-line boxes
  (`textBoxes` of `DOMSnapshot`) would fix it; the reader of the layout is not in my files.
- **The name of a control that holds lists.** A name takes its gaps and marks from the text
  runs directly under it (`Builder::finish`). Runs deeper down, such as the legs and steps
  inside a route button, do not reach it. On the recording of the real directions page the
  long name of a route still reads `4호선지하철 7분` and `11:40사당행숙대입구역 방면` where its own
  child lines read `4호선 지하철 · 7분` and `11:40 사당행 · 숙대입구역 방면`. `extract text` prints
  the name, so its route lines have the same run-together spots: every fact is there, not
  every space. Taking the gaps of deeper runs into `Node.shown` would fix it; it touches how
  `find` matches a name, and I left it for a round with time to test it.
- The directions fixture draws `11:40` and `사당행` with no gap between them, where the real
  page has one; the child line of the fixture reads `11:40사당행 · 숙대입구역 방면`. No test
  hangs on it.
- **`ad`** is taken from a lone word in the item. An item that is not an advertisement and
  holds a lone `광고` (a tab of a menu, say) would be marked. Not seen on the pages recorded.
- **Marks are a judgement from boxes.** A gap of text-height change or of a wide distance is a
  mark; a design that draws one phrase in two sizes gets a mark in the middle of it. The name
  the ref is bound to is not touched by this.
- **Whole-page checks take every ref.** On a page known by its title or its words nothing can
  be clicked through a ref, also not a harmless link (Naver's block page has a link to its
  help centre). `goto` still works. That follows the ruling as I read it; say so if a link
  should stay.
- **A nameless checkbox takes the text before it as its hint** (`hint_from_neighbours`), which
  misleads on Yes24, where that text belongs to the item above. Seen, not changed: not one of
  my items.
- **F**: the nameless per-item button, above.
- `FindMatch` in the JSON cannot say that a ref is the holder's (section 2).

## 7. Real loads made

Five page loads, 11:33-11:41 KST, all in my own container on the build of 11:33 (the checkout
before any of my changes), fresh profile, no sign-in. Read back from the log of my own
commands:

1. 11:33 `map.naver.com/p/search/노들섬`. In that document, until 11:38: eight click steps (on
   the place, its hours, the directions button and inside the directions panel; some were
   refused as `stale_ref`, section 1.1), one tab that a click opened and I closed, and two
   fills in the fields of the directions panel, `서울역` and `국립중앙박물관`. (A, C, D, G, 4, T2,
   T3.)
2. 11:38 `map.naver.com/p/search/강남역 카페`, and one click on 길찾기. (I, F, H.)
3. 11:40 `search.naver.com/search.naver?query=달러 환율`. (P.)
4. 11:40 `www.yes24.com/main/default.aspx`, and one search typed into its search box,
   `소년이 온다`, with Enter. (L, R, K.)
5. 11:41 `www.gmarket.co.kr/n/search?keyword=무선 마우스`: Cloudflare's check came. Nothing in
   it was clicked or typed; the page was recorded and the tab left for a fixture page 16
   seconds later. (N.)

What was typed into real sites: two place names and one book title. No account, nothing
personal. No real site was loaded after 11:41. The recordings of these pages are in the scratch
directory of this session and were not copied into the repo; the fixtures are written by hand
after their structure, with made-up names and numbers.

## 8. Checks run, and what is left

- `cargo test -p nb-driver`: 155 pass at 12:33 after my last change, 156 at 12:52 (one test
  of the control builder came in between); `CARGO_TARGET_DIR=target/reader`.
- `rustfmt --edition 2024 --check` on my six files: clean. I did not run `cargo fmt`, which
  would touch files of others.
- `cargo clippy -p nb-driver --all-targets -- -D warnings`: nothing in my six files. It stops
  on 12 findings in `act.rs`, `address.rs`, `element.rs`, `lib.rs`, `model.rs`, `policy.rs`
  and `steps.rs`, which are in the fix round of the control builder.
- No `unwrap` or `expect` outside tests in my files.
- New recordings (17): `real-place-panel`, `real-place-hours`, `real-directions`,
  `real-result-list`, `real-collapsed-selects`, `real-bot-check-cloudflare`,
  `real-bot-check-title`, `real-turnstile-form`, `real-block-page`, `real-captcha-question`,
  `real-recaptcha-checkbox`, `real-recaptcha-enterprise`, `real-recaptcha-challenge`,
  `real-recaptcha-enterprise-challenge`, `real-recaptcha-badge`, `real-hcaptcha`,
  `real-about-blocks`.
- Pinned files of older pages that changed: `checkout.extract-text`,
  `form-post.{act-goto,extract-form,extract-text,interactive,viewport}`,
  `frame-nested.extract-text`, `hostile-text.extract-text`, `selects.{extract-form,full}`,
  `unnamed.{extract-text,full}`, `states.full`, `real-joined-names.full`.
- The fixture pages are served by the fixture server like the others; the product image does
  not hold them.

Left on the machine:

- The image `localhost/budeul-browser:reader` (d87bc6b2ca10, built 12:36 from the tree as of
  12:29), for whoever wants to compare with `:realsite`. It is mine to remove; say so and I
  remove it, or remove it by its tag.
- `target/reader/`, my cargo target directory.
- Removed: my containers `budeul-browser-reader`, `budeul-browser-reader-before` and
  `budeul-browser-reader-e2e`, their volumes and their token secrets. `:realsite` and
  everything of others was not touched; nothing was pruned.
