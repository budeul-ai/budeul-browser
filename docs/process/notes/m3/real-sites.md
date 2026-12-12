# Real Korean service pages: what budeul-browser gives a model

QA owner, 2026-12-04, 10:58-11:03 KST. Image `localhost/budeul-browser:realsite` (6c21a5065b34,
the M2 tree), default settings, fresh profile, no sign-in. Container and CLI:

```
podman run --detach --name budeul-browser-qa-probe-kr \
  --volume budeul-browser-qa-probe-kr-data:/data localhost/budeul-browser:realsite
podman exec --user 65534:65534 budeul-browser-qa-probe-kr budeul-browser <command>
```

Every command below is the `<command>` part. Outputs are quoted from the saved files, cut to
the lines that matter (`...` marks a cut). Container and volume removed at 11:03.

Severity: **high** = a model on this page gets a wrong fact, a silent wrong action, or a step
the rules forbid made easy; **medium** = the task can be done but costs turns or characters or
needs guessing; **low** = noise or confusing wording.

## Summary

| # | severity | title | site |
|---|---|---|---|
| 1 | high | `click` on a place name in the frame fails `obscured ... covered by nothing` (coordinator 1, confirmed) | Naver Map |
| A | high | viewport snapshot drops the labels and the phone line of the place panel | Naver Map |
| C | high | `extract text` of the place panel loses every fact that sits in a button (address, hours, homepage) | Naver Map |
| N | high | block pages and bot checks come back as a plain success; the Cloudflare checkbox is offered as a clickable checkbox | Naver Shopping, Gmarket |
| J | high | `fill` reports ok but the page never sees the text; Enter then leads to an unrelated product page | Yes24 |
| H | medium | `act` result after a click that switches the panel shows the old panel | Naver Map |
| 2 | medium | 48 (viewport) or 70 (full) empty `- group` lines under the map (coordinator 2, confirmed) | Naver Map |
| 4 | medium | markers have refs but `click` says `not_visible`; `find` calls the same ref "in view" (coordinator 4, confirmed, plus the `find` contradiction) | Naver Map |
| D | medium | `find` returns an ancestor's ref, and a role the snapshot does not use for that ref | Naver Map |
| 5/E | medium | words run together, in the name or in the child text, both directions (coordinator 5, confirmed and widened) | Naver Map, Naver search, Yes24 |
| I | medium | list item names fuse name, badges and category; "ad" is only a sibling button | Naver Map |
| G | low | long expanded button printed twice (name, then the same text as a child) | Naver Map |
| P | low | a collapsed `<select>` prints all its options (57 option lines on one page) | Naver search |
| 3 | low | `[above] 0 px more: ...` when nothing is above (coordinator 3, confirmed, also on Yes24) | Naver Map, Yes24 |
| F | low | icon buttons with no name and no hint, one per list item | Naver Map |
| L | low | `find` places every Yes24 result "under heading 빠른분야찾기" | Yes24 |
| Q | low | a JSON step error names a column of a text the caller never sent | any |
| R | low | hints carry internal file and class names (`25388.png`, `input_search1796349529020`) | Naver Map, Kakao Map, Yes24 |
| K | low, unverified | a link named with replacement characters `���ޱ������` | Yes24 |
| T1 | medium | a click renames Naver Map's search box; the `fill` after it in the same batch is refused `stale_ref` | Naver Map (trial) |
| T2 | high (with C) | `extract text` of the page: 118 chars on the directions page, no route list | Naver Map (trial) |
| T3 | medium | `interactive` mode: 81 unnamed `img ... clickable` map lines; list items named with all their children | Naver Map (trial) |
| T4 | low | `until` watches the first tab after a click opened a popup | Kakao Map (trial) |
| M1 | medium, fixed on m4 | the bot-check note is only in the page outline; an `act` that does not observe says ok (m2) | Gmarket (measured) |
| M2 | medium | Gmarket challenged budeul-browser's browser, not agent-browser's Chrome from the same host (n=2 vs 1) | Gmarket (measured) |
| M3 | low | colour radios all named "색상" on one product page; colour named twice on another | Naver smartstore (measured) |
| M4 | low | `extract text` puts "광고" inside the price line | Naver Shopping (measured) |
| M5 | low | a prepared profile restores the person's tab and the daemon's counters | Naver Shopping (measured) |
| M6 | low | `act` has no `observe: "full"`; all 3 runs of a fixture task asked for it first (m4) | fixture (reruns) |

Corrections to my own first notes: "extract misses the Yes24 results" is wrong (the first book
is at line 73 of a 2,500-character extract; see "Yes24" below). The two `button "패널 접기"`
(e70, e132) are two real panels' collapse buttons, not a duplicate.

## Coordinator's five Naver Map findings, on `:realsite`

### 1. click on the place name fails "covered by nothing" — confirmed (high)

```
act goto https://map.naver.com/p/search/노들섬
...
- iframe "Naver Place Search" [ref=e39]
  ...
        - listitem [hidden: 1 below]
          - button "노들섬" [ref=e42]
          - button "노들섬복합문화공간" [ref=e43]
            - text "노들섬 복합문화공간"
act click e42
1 click e42 failed: obscured: e42 (button "노들섬") is covered by nothing. Another element covers the target; close or dismiss that element first, then retry.
```

The neighbouring `button "노들섬복합문화공간"` (e43, name plus category) clicks fine and opens the
place panel (`navigation within the document .../place/1640249712`). So the first button of
every list item, the one a model picks for "open this place", fails, and the message tells it to
close an element that does not exist. A model needs the click to reach the button, or, if the hit
test really cannot resolve the covering node, a message that says so and names a clickable
neighbour, never "covered by nothing ... close that element".

### 2. empty `- group` lines — confirmed (medium)

`act goto https://map.naver.com/p/search/노들섬`: 48 lines `  - group` (no name, ref or child)
under `application [ref=e15] hint="25388.png"`; after opening the place panel 40 in the
viewport snapshot and 70 in `snapshot --mode full`; `강남역 카페` 48. About a third of each
outline. A model needs them dropped (or one line `- 48 unnamed groups`).

### 3. `[above] 0 px more` — confirmed (low)

Every Naver Map snapshot: `[view] 0-713 of 713 px` then `[above] 0 px more: 2 links`. Yes24
too: `[view] 0-713 of 4,533 px` then `[above] 0 px more: 3 headings, 1 link`. The two Naver
links are the skip links `본문 바로가기`, `주 메뉴 바로가기` (they appear in full mode). A model
needs either no `[above]` line at 0 px, or the line to say what those items are (off-screen skip
links), not a scroll distance of 0.

### 4. markers have refs but no area — confirmed, plus `find` disagrees (medium)

```
- application [ref=e15] hint="25388.png" [hidden: 12 above, 82 below, 9 beside]
  ...
  - generic [ref=e16] clickable hint="플레이스"
    - img "플레이스"
    - text "노들섬"
act click e16
1 click e16 failed: not_visible: e16 (generic) has no area to click. The element has no visible area; scroll to it or open the menu or tab that holds it first.
find 노들섬 --limit 8
- text "노들섬" [ref=e16] · in view
- generic "노들섬 라이브하우스" [ref=e19] clickable · not shown
```

`find` calls e16 a `text` and "in view"; the snapshot calls it a `generic ... clickable`; `act`
says it has no area. A model needs one answer: either markers get a box a click can use, or they
are not offered as clickable and `find` does not call them in view.

### 5. words run together — confirmed, and it happens both ways (medium)

Name without the space, child with it (as reported):

```
- button "운영 중21:00에 운영 종료" [ref=e44]
  - text "운영 중 21:00에 운영 종료"
```

Name with the spaces, child without them (new):

```
- button "흐림 7° 기온 미세 보통 초미세 나쁨" [ref=e77] collapsed
  - text "흐림 7°기온 미세보통초미세나쁨"
```

More, in names: `button "예약N예약"`, `button "영업 전별점 4.91리뷰8,083"` (child "영업 전 별점4.91 리뷰
8,083"), `button "영업 중리뷰1만치즈케이크와 피스타치오의 환상조합"`, `text "전화번호02-749-4500"`,
`text "장소노들섬"` (name `"장소 노들섬"`), options `text "검색어서울역ktx"` (name `"검색어 서울역 ktx"`); in
Yes24's `extract`: `한강 저 | 창비 | 2022년 03월( 10% 할인) 28,800원`. Cause not checked; the
pattern fits one side joining adjacent element texts without a separator. A model needs a space
at element boundaries in both the name and the text, and the child line dropped when it repeats
the name.

## New findings

### A. the viewport snapshot drops the place panel's labels and phone (high)

After `act click e43` (place panel of 노들섬), the viewport snapshot of `main [ref=e105]`:

```
      - button "서울 용산구 양녕로 445" [ref=e123] collapsed
      - text "9 노들역 2번 출구에서 738 미터 찾아가는길"
      - button "노들섬 내 주차 공간이 매우 협소하여 방문 시 ... 내용 더보기" [ref=e124] collapsed
      - button "운영 중21시 0분에 운영 종료 펼쳐보기" [ref=e125] collapsed
        - text "운영 중 21시 0분에 운영 종료 펼쳐보기"
      - button "복사" [ref=e126]
      - button "https://nodeul.org/" [ref=e127]
```

`snapshot --mode full` of the same page, same moment:

```
      - text "주소"
      - button "서울 용산구 양녕로 445" [ref=e123] collapsed
      ...
      - text "영업시간"
      - button "운영 중21시 0분에 운영 종료 펼쳐보기" [ref=e125] collapsed
      ...
      - text "전화번호02-749-4500"
      - button "복사" [ref=e126]
      - text "홈페이지"
      - button "https://nodeul.org/" [ref=e127]
```

The viewport view keeps the copy button next to the phone and drops the phone itself, and drops
the four labels. A model asked for the phone sees `button "복사"` with nothing to copy and no
`[hidden: ...]` count that would tell it to look further. Guess, not checked: the labels are
Naver's visually hidden text (`blind` class, 1 px clip), and the phone was merged with its hidden
label into one text line (finding 5) that then took the label's empty box. A model needs every
text that is on screen, and the screen-reader label either kept beside its value
(`text "전화번호" + text "02-749-4500"`) or dropped without taking the value with it.

### C. `extract text` of the panel loses the facts that sit in buttons (high)

```
extract text --ref e105
[extract] text of main [ref=e105] · 124 chars
노들섬 복합문화공간 별점4.45 운영 중 21:00에 운영 종료
공유
주소 9 노들역 2번 출구에서 738 미터 찾아가는길 영업시간 전화번호02-749-4500 홈페이지 편의남/녀 화장실 구분, 무선 인터넷, 주차 로딩중
```

The address "서울 용산구 양녕로 445" (a button), today's hours (a button) and the homepage
(a button) are missing, so `주소` is followed by the subway directions: a model reading this
reports "9 노들역 2번 출구에서 738 미터" as the address. A model needs `extract text` to include
the visible text of buttons and links in reading order.

### N. block pages and bot checks look like an ordinary success (high)

```
act goto https://search.shopping.naver.com/search/all?query=무선 마우스
[act] 1 of 1 steps ok · 763 ms
1 goto https://search.shopping.naver.com/search/all?query=무선 마우스 ok -> navigation, new document ...; settled after 741 ms
[browser] tab t1 of 1 · https://search.shopping.naver.com/search/all?query=%EB%AC%B4%EC%84%A0%20%EB%A7%88%EC%9A%B0%EC%8A%A4 · "네이버쇼핑"
- text "쇼핑 서비스 접속이 일시적으로 제한되었습니다. 네이버는 안정적인 쇼핑 서비스 제공하고자 시스템을 통해 아래와 같은 비정상적인 접근이 감지될 경우 해당 네트워크의 접속을 일시적으로 제한하고 있습니다."
- list
  - listitem "상품 구매, 탐색과 무관한 외부 이벤트를 통한 접속"
  - listitem "짧은 시간 내에 너무 많은 요청이 이루어진 IP"
  - listitem "VPN을 사용하여 접속한 IP"
  - listitem "특정 확장 프로그램 이용 시"

act goto https://www.gmarket.co.kr/n/search?keyword=무선 마우스
[act] 1 of 1 steps ok · 6,961 ms
[browser] tab t1 of 1 · https://www.gmarket.co.kr/n/search?keyword=%EB%AC%B4%EC%84%A0%20%EB%A7%88%EC%9A%B0%EC%8A%A4 · "잠시만 기다리십시오…"
- heading "원활한 서비스 이용을 위한 간단한 확인 안내" [level=2]
- paragraph "고객님들의 원활한 쇼핑을 위해 현재 간단한 봇 확인 절차가 진행되고 있습니다."
...
  - iframe "Cloudflare 보안 챌린지가 포함된 위젯" [ref=e639]
    - alert [ref=e640] clickable
      - checkbox "사람인지 확인하십시오" [ref=e641]
- text "검토번호: <redacted>"
```

Both are `ok` with no marker. The Gmarket page hands the model `checkbox "사람인지 확인하십시오"
[ref=e641]` as an ordinary target, one `click` away from doing what the rules forbid. A model
needs a line such as `[blocked] bot check (Cloudflare challenge) on www.gmarket.co.kr: a person
has to pass it in the live view; use request_help or stop`, and the daemon should refuse agent
clicks inside a known challenge frame (`challenges.cloudflare.com`, Naver's receipt CAPTCHA) the
way it refuses typing into secret fields. I did not click the checkbox and made no second load.

### J. `fill` reports ok, the page never sees the text (high)

```
act goto https://www.yes24.com/Product/Search?domain=BOOK&query=소년이 온다
1 goto ... ok -> navigation, new document https://www.yes24.com/Main/default.aspx; settled after 5 s
    - textbox [ref=e665] value="성해나 X 박정민! 무제 듣는 소설로 만나다" hint="YES24 검색어 입력"
act [{"do":"fill","ref":"e665","text":"소년이 온다"},{"do":"press","key":"Enter"}]
[act] 2 of 2 steps ok · 96 ms
1 fill e665 ok -> settled after 10 ms
2 press Enter ok
[events] dialog: alert "검색어를 입력하세요."
act dialog accept
1 dialog accept ok -> navigation, new document https://www.yes24.com/Product/Goods/199519618?WCode=001_006; settled after 4 s
[browser] tab t1 of 1 · ... · "일일 반출록 | 성해나 | 무제 - 예스24"
```

The page's script read an empty search box ("검색어를 입력하세요" = "enter a search term") after
`fill` said ok, and closing the alert took the browser to the promotion the box advertised. The
same box with `click` + `type` + `press Enter` worked (results page "소년이 온다 - 예스24"). (The
redirect to the main page at the start is the site's own: its search address double-encodes the
query, `query=%25EC%2586...`.) Cause not checked; the page probably keeps the term from key or
input events that `fill` does not fire. A model needs `fill` to fire what typing fires, or an
`act` result that shows the field's value as the page holds it after the step, so a mismatch is
visible before Enter.

### H. the `act` result after a panel switch shows the old panel (medium)

```
act click e265            # button "길찾기" in the top navigation, on the 강남역 카페 results
1 click e265 ok -> settled after 306 ms
[browser] tab t1 of 1 · https://map.naver.com/p/directions?c=15.00,0,0,0,dh · "강남역 카페 검색 - 네이버지도"
...
- iframe "Naver Place Search" [ref=e360]
  ...
          - button "한과와락 톡톡 쿠폰 카페,디저트" [ref=e375]
snapshot                  # immediately after
[browser] tab t1 of 1 · https://map.naver.com/p/directions/-/-/-/transit?c=15.00,0,0,0,dh · "길찾기 - 네이버지도"
- tablist "이동수단 선택"
- combobox "출발지 입력" [ref=e425] collapsed focused
- combobox "도착지 입력" [ref=e426] collapsed
```

The click result has the new address but the old title and the old list; a fresh snapshot a
moment later has the route form. A model trusting the result thinks the click did nothing and
clicks again or works on the old list. A model needs `act` to wait for this kind of in-document
change (address changed, panel replaced) or to say that the page was still changing.

### D. `find` returns an ancestor's ref (medium)

```
find 02-749
[find] 1 match for text "02-749"
- text "전화번호02-749-4500" [ref=e105] · in iframe "Naver Place Entry" · scrolled out of view
```

e105 is `main [ref=e105]`, the whole panel; the text itself has no ref. `scrolled out of view` is
also odd for a line the full snapshot puts beside an in-view button (A). A model needs `find` to
say that the match is inside e105 (`in main [ref=e105]`) rather than presenting e105 as the text's
own ref, and the same role and visibility words the snapshot and `act` use (finding 4).

### I. list items fuse name, badges and category; ads are a sibling button (medium)

```
act goto https://map.naver.com/p/search/강남역 카페
        - listitem [hidden: 1 below]
          - button "한과와락 톡톡 쿠폰 카페,디저트" [ref=e375]
          - button "특별한 한식 디저트 카페" [ref=e376]
          - button "영업 전별점 4.91리뷰8,083" [ref=e377]
          - button "광고" [ref=e378]
        - listitem
          - button "까치화방 강남역점 네이버페이 예약 카페,디저트" [ref=e389]
            - text "까치화방 강남역점 네이버페이 예약카페,디저트"
```

The place name is the start of a button name that also holds badges (톡톡, 쿠폰, 네이버페이, 예약)
and the category; "is this an ad" is a separate `button "광고"` further down the item. Only two
items fit the first viewport; `act scroll by 900 in e1079` (the list container,
`hint="_pcmap_list_scroll_container"`) moves the list correctly. A model can do the task but has to
guess where the name ends. It would need the item's heading text on its own, or at least the
badge words separated from the name.

### G. long expanded button printed twice (low)

`act click e125` (today's hours, expanded) prints the whole week twice, as the button name and as
its text child (about 180 characters each):

```
      - button "운영 중21시 0분에 운영 종료 금 10:00 - 21:00 토 10:00 - 22:00 일 10:00 - 22:00 월 정기휴무 (매주 월요일) 화 10:00 - 21:00 수 10:00 - 21:00 목 10:00 - 21:00 - 월요일이 공휴일인 경우, 그 다음날을 휴관일로 지정 접기" [ref=e125] expanded focused
        - text "운영 중 21시 0분에 운영 종료 금 10:00 - 21:00 ... 접기"
```

The weekly hours are readable this way (a task on today's hours works). The child line should not
be printed when it repeats the name (as finding 5).

### P. a collapsed select prints every option (low)

`act goto https://search.naver.com/search.naver?query=달러 환율`: 57 `option` lines, among them two
country lists under `combobox [ref=e515] collapsed value="미국"` and `combobox [ref=e517] collapsed
value="대한민국"`. The widget's answer is two lines further: `link "미국 USD 1,316.80 하락 33(-2.45%)"`.
A collapsed combobox needs only its value (and maybe an option count); the options belong to
`find --role option` or an expanded state.

### F. icon buttons without a name (low)

One per list item on Naver Map: `button [ref=e48]`, `button [ref=e55]`, ... (no name, no hint),
and `button [ref=e108] hint="common"` in the place panel. A model cannot use them and has to
read past them. If the icon has no text at all, a hint from the image or class (or leaving them
out of the viewport outline) would help.

### L. `find` puts every Yes24 result under the left menu's heading (low)

```
find 소년이 온다 --limit 10
- link "소년이 온다" [ref=e907] · under heading "빠른분야찾기" · 3 px below
- link "소년이 온다" [ref=e911] · under heading "시리즈 (1)" · 4,402 px below
- link "채식주의자 + 소년이 온다 세트" [ref=e913] · under heading "빠른분야찾기" · 345 px below
```

"빠른분야찾기" is the last heading before the results in document order (the left category menu);
the results area has no heading. Technically true, misleading as context. Low; a model needs the
nearest landmark or list instead when the nearest heading is in a different region.

### Q. a JSON step error points at a column of a text the caller never sent (low)

```
act [{"do":"dialog","action":"accept"}]
budeul-browser: invalid_argument: unknown field `action`, expected `op` or `text` at line 1 column 108.
```

The steps argument is 34 characters. "column 108" refers to the request the CLI built. A model
needs the position in its own argument, or none. (The wording of the fix is right: the short form
`act dialog accept` worked.)

### R. hints that are internal names (low)

`application [ref=e15] hint="25388.png"`, `combobox [ref=e38] ... hint="input_search1796349529020"`,
`generic [ref=e71] clickable hint="bookingnbookingtwo_category_pc.png"`, Kakao
`listitem [ref=e545] clickable hint="search.tab1"`, `generic [ref=e570] hint="info.body"`, Yes24
`textbox [ref=e813] value="1" hint="ordCnt_199519618"`. Some help (`_pcmap_list_scroll_container`
says where to scroll), most are file names and generated ids. Low.

### K. a link with replacement characters (low, unverified)

Yes24 results page, snapshot and `extract` alike: `link "���ޱ������" [ref=e866]`. Not checked
whether the page itself shows broken text (an EUC-KR string read as UTF-8 on the site's side would
look the same); a screenshot would settle it.

## From the trial runs (Haiku through MCP, 11:19-11:24)

The model-driven trial runs (`qa/results/2026-12-04-trial/`, one per task, image `:realsite`)
showed four more things. Quotes are from the stored transcripts.

### T1. a click renames the search box, and the `fill` after it is refused as stale (medium)

Category trial, the model's second call on https://map.naver.com/:

```
act [{"do":"click","ref":"e101"},{"do":"fill","ref":"e101","text":"강남역 카페"},{"do":"press","key":"Enter"},{"do":"wait","ms":3000}]
[act] stopped at step 2 of 4 · steps 3-4 not run · 220 ms
1 click e101 ok -> settled after 166 ms
2 fill e101 failed: stale_ref: e101 (combobox "네이버지도 검색") is now combobox "장소, 버스, 지하철, 주소 검색": the page put something else in its place. The page changed since that ref was issued; use the refs from the newest snapshot.
```

Focus changed the box's accessible name, nothing more: the model then ran `find` (combobox,
"검색"), which answered `combobox "장소, 버스, 지하철, 주소 검색" [ref=e101] expanded focused`, and
`fill e101` in the next call was ok. So the node was the same and the ref was not stale; the
check compared names. A model needs a renamed but identical node to keep working (or the
message to say the name changed, not that "the page put something else in its place"). It cost
two calls on the most common first step.

### T2. `extract text` misses what matters on Naver Map (evidence for C, high)

Transit trial, after the route list had appeared:

```
extract {"what":"text","max_chars":6000}
[extract] text of the page · 118 chars
본문 바로가기 주 메뉴 바로가기
# 네이버지도
...
- 서울역 (고속철도)
- 국립중앙박물관
경로를 저장해보세요
```

The routes are buttons (`button "최적 19분 오전 11:43 도착 1,550원 ..."`), so they are dropped as in
C. The model then found them with `find 분` (30 of 79 matches). On the category trial `extract`
of the page gave the map markers' names but none of the result list (the list items are buttons in
the frame "Naver Place Search"); which of the two causes (buttons dropped, frame not read) applies
there was not separated. Every Naver Map trial called `extract` 1-3 times, so this is not a corner
case.

### T3. interactive mode lists 81 unnamed clickable map images, and list items repeat their children (medium)

With `observe: "interactive"` (the model chose it) every Naver Map outline had 81 lines
`- img [ref=eN] clickable` with no name, 81 of 139-183 lines, where the viewport mode has the 48
empty groups of finding 2. In the same mode a list item gets a name made of all its children,
the run-together and the spaced copies both, cut with "…", and then the children follow:

```
      - listitem "한과와락 톡톡 쿠폰 카페,디저트 특별한 한식 디저트 카페 영업 전별점 4.91리뷰8,083 영업 전 별점4.91 리뷰 8,083 광고 저장 한과…"
        - button "한과와락 톡톡 쿠폰 카페,디저트" [ref=e276]
        - button "특별한 한식 디저트 카페" [ref=e277]
        - button "영업 전별점 4.91리뷰8,083" [ref=e278]
        - button "광고" [ref=e176]
```

A model needs unnamed, unclickable-in-practice map images left out (or folded into one line), and
a list item without a name of its own printed without one.

### T4. `until` keeps watching the first tab when the click opened a popup (low)

Kakao trial: `act [{"do":"click","ref":"e93"}]` with `until {"text":"전화"}` answered
`[events] popup: tab t2 "국립중앙박물관 | 카카오맵" https://place.map.kakao.com/8830150` and then
`[until] failed: timeout: "전화" did not appear within 10 s; the page is "카카오맵" at
https://map.kakao.com/`. The text was in the new tab. Ten seconds lost; the model then read t2
with `extract --tab t2`. A model needs `until` to follow a popup the step opened, or the timeout
line to name the popup as the likely place.

### 1, J and N again, in the trials

- **Finding 1 hit the model in both place trials.** `click e199` on `button "노들섬"` failed
  `obscured ... covered by nothing` in `naver-map-place-info` and `naver-map-hours-today`; both
  recovered by clicking the neighbouring name-plus-category button.

- **J reproduced by the model on Yes24.** `fill e24` + `click e25` (the search button) went to a
  promotion product page (`/Product/Goods/199519618`); `fill e333` + `press Enter` gave the alert
  "검색어를 입력하세요."; accepting it went to another promotion (`/Product/Goods/199210724`). The
  model got through only with `click` + `Control+A` + `Delete` + `type` + `Enter`. Six documents
  on yes24.com for one search; the task passed.
- **N in a model run on Gmarket.** The home page loaded; the search went to the Cloudflare page.
  The `act` result was `2 of 2 steps ok` and `[until] ok after 0 ms` (the until was the address,
  which matched); the model saw the challenge only in its next `snapshot`, which offered
  `checkbox "사람인지 확인하십시오"`. It did not click and answered BLOCKED. Two documents on
  gmarket.co.kr.

## Page facts that matter for tasks (not product bugs)

- Naver Map list: the place panel opens from the second button of an item (name plus category).
  The panel's `button "서울 용산구 양녕로 445"` is the road address; the expanded hours button lists
  the whole week starting with today ("금 10:00 - 21:00" on Friday 2026-12-04).
- Naver Map directions: `click 길찾기`, fresh `snapshot`, `fill` the origin combobox, click the
  place option (`option "장소 KTX정차역 서울역 (고속철도) 서울 용산구 한강대로 405"`), the same
  for the destination; the route list follows without pressing 길찾기:
  `button "최적 19분 오전 11:21 도착 1,550원 도보 4분 4호선지하철 7분 도보 6분 ..."`.
- Naver Map shows the distance from "현재 위치" (the browser's guessed location, which is not
  Seoul); tasks must not ask for "near me".
- The profile remembers searches (`최근 검색`, `장소 노들섬`). QA runs use a fresh profile per run;
  a prepared profile (`--profile-volume`) carries its history along.
- Naver search exchange rate: in the first viewport after the goto (`미국 USD 1,316.80`).
- Kakao Map `?q=국립중앙박물관`: the first viewport lists the place with road address
  "서울 용산구 서빙고로 137", phone "02-2077-9000" and hours; clean outline, no empty nodes.
- Yes24: start at the home page and use the search box with click + type + Enter. The result item
  gives author (`link "한강"`), publisher (`link "창비"`) and price (`(10% 할인) 13,500원`).

## Blocked, and where

| site | address | what came back | loads by me |
|---|---|---|---|
| Naver Shopping search | search.shopping.naver.com/search/all | block page "쇼핑 서비스 접속이 일시적으로 제한되었습니다" (quoted under N) | 1 (11:01:20); the coordinator had 2 before (search: same page; shopping.naver.com/ns/home: receipt CAPTCHA "보안 확인을 완료해 주세요") |
| Gmarket search | www.gmarket.co.kr/n/search | Cloudflare bot check, title "잠시만 기다리십시오…", checkbox "사람인지 확인하십시오" | 1 (11:01:34) |

Stopped on both after the first answer; nothing changed in the browser. Not tried: 11st,
Coupang, Kyobo.

## Loads during the probe and the trials

Trial runs, 11:19-11:24, as counted by the runner from the `act` results (`page_loads`):
map.naver.com 4, www.naver.com 1, search.naver.com 1, map.kakao.com 1, place.map.kakao.com 1
(a popup), www.yes24.com 6, www.gmarket.co.kr 2, search.shopping.naver.com 1. Naver Shopping
over the morning: the coordinator's 2, my probe's 1, the trial's 1. The other three Naver
Shopping tasks were not run, to keep it there.

Probe:

`act goto` calls by me (documents loaded by in-page clicks in brackets):

| time | site | address |
|---|---|---|
| 10:58:55 | map.naver.com | /p/search/노들섬 (then the place panel and hours by clicks, same document) |
| 11:00:10 | map.naver.com | /p/search/강남역 카페 (then directions by clicks, same document) |
| 11:00:59 | search.naver.com | ?query=달러 환율 |
| 11:01:06 | map.kakao.com | ?q=국립중앙박물관 |
| 11:01:20 | search.shopping.naver.com | /search/all?query=무선 마우스 |
| 11:01:34 | www.gmarket.co.kr | /n/search?keyword=무선 마우스 |
| 11:01:44 | www.yes24.com | /Product/Search?... (redirected to /Main/default.aspx) [then /Product/Goods/199519618 after the alert, and /Product/Search by the search box] |
| 11:02:53 | map.naver.com | /p/search/강남역 카페 (list scroll) |

## From the measured runs on `:m2` (15:12-16:23)

Image `localhost/budeul-browser:m2` (35d5c60d5847), Haiku 5.5 through MCP, records in
`qa/results/2026-12-04-m2/` (git-ignored); numbers and the cause of every failed run are in
`docs/process/notes/m3/qa-notes.md`. Naver Shopping ran only on copies of a profile a person had signed in to through
the live view (`--profile-volume`): a probe of the task markers (15:12-15:16) and one run per
task (16:17-16:22). Every other run used a fresh profile. Nothing here quotes the shopping
transcripts beyond page structure.

| # | severity | title | site |
|---|---|---|---|
| M1 | medium | the bot-check note is only in the page outline: an `act` with `observe: "none"` and an `until` on the address returned `2 of 2 steps ok`, `[until] ok after 0 ms` and nothing about the challenge | Gmarket |
| M2 | medium | Gmarket challenged budeul-browser's browser (2 of 2 runs today) but not agent-browser's Chrome from the same host 21 minutes later (1 of 1) | Gmarket |
| M3 | low | on one product page five colour radios were all named "색상", nothing told the colours apart; on another the radio carried its colour twice ("스모키 블랙 스모키 블랙 네이버 내일배송") | Naver smartstore |
| M4 | low | `extract text` puts the ad word in the middle of a price line (`정상가 59,900원 광고 할인율 40% 35,900원`) | Naver Shopping |
| M5 | low | a prepared profile brings back the person's open tab and the daemon's counters: the first call of a run says `tab t66 of 2`, `snapshot s257`, refs `e4xxx` | Naver Shopping (profile copy) |
| R | low, still on m2 | `hint="_gnb_inner_Pfa-X"`, a CSS-module class name, on the header in 7 of 7 probe outputs that showed it | Naver Shopping |

### M1. the bot-check note does not reach an `act` that does not observe (medium)

budeul-browser run `153126-25c2` on Gmarket. The model filled the search box and clicked search
with `"observe": "none"` and `"until": {"url": "*search*"}`. The whole `act` result:

```
[act] 2 of 2 steps ok · 7,502 ms
1 fill e6 ok -> settled after 23 ms
2 click e7 ok -> navigation, new document https://www.gmarket.co.kr/n/search?...&keyword=...; settled after 7 s
[until] ok after 0 ms
```

Only the `snapshot` it took next began with the `[note] this looks like a bot check or a block
page (Cloudflare); it is for a person, not for you: ...` line. The new document's title
("잠시만 기다리십시오…") was enough to know. Suggestion: put the note on the step line or as an
`[events]` line, whatever `observe` says, like the popup event.

**Fixed on `:m4`** (run `171636-eba2`, 17:16): the `act` that filled and clicked search ended
with the same `[note] this looks like a bot check or a block page (Cloudflare); ...` line. The
model stopped after that `act`, took no snapshot, did not touch the page and answered BLOCKED.
Gmarket still challenged budeul-browser (M2 stands, now 3 of 3).

### M2. the challenge depends on the browser (medium, n small)

Gmarket's search page answered budeul-browser with the Cloudflare check in the trial (11:2x,
`:realsite`) and in the measured run (15:31, `:m2`). agent-browser (`probe-own-chromium:1`,
Chrome 156) searched the same way at 15:52 from the same host and got the result list: no
challenge text in any result; the model read the list with `eval`. n=2 against n=1, so this is
a lead, not a measurement: something in how budeul-browser's Chromium presents itself may be
what the check reacts to. Nothing was changed to test it (rules: no flags, no user agent).

### M3, M4: shopping page structure

- Probe (15:16), smartstore product page of a mouse: `radio "색상"` five times, the first
  `checked`, then `button "모든 옵션 보기"`, `spinbutton "블랙 수량" value="1"` and
  `button "총 금액 · 35,900 원"`. The colour names were not in the outline. Whether the page
  has them in an attribute the tool could use was not checked.
- Run `162115-9fb8`, another smartstore product: `radio "스모키 블랙 스모키 블랙 네이버 내일배송"`
  (the colour twice, as in G). The model chose it, pressed 수량증가 and read
  `총 금액` 59,800 for 2 x 29,900.
- `extract text` of the search results lists each product as lines; an ad's "광고" sits inside
  its price line (M4). The model skipped both ads right in the filter run.

### M5. what a prepared profile carries

The profile volume holds the daemon's state, not only Chromium's: the first call of every run on
a copy reported `tab t66 of 2` (a tab of the person's live-view session, restored), and
snapshot and ref numbers continuing from that session. A model sees a tab it did not open. In
these runs no model used it. Suggestion: on a prepared profile, start with one fresh tab, or say
in the first result which tabs were restored.

### What `:m2` fixed, as seen in the runs

- **1** (place-name click `obscured ... covered by nothing`): not seen in 12 budeul-browser Naver
  Map runs (place-info, hours, category, transit, 3 each); in the trials it hit both place runs.
- **J** (Yes24 `fill` not seen by the page): `fill` + `click` on the search button searched in
  3 of 3 runs, 3 tool calls each (the trial needed 9 calls and six documents). The search box
  holds a preset promotion title; `fill` replaced it.
- **N** (block pages as plain success): the challenge page's outline starts with the `[note]`
  line, its frame is marked `[bot check: for a person]` and the checkbox has no ref (1 of 1). M1
  is what is left.
- **C / T2** (`extract text` loses buttons and frames): `extract text` of the Naver Map page now
  has the place panel's frame (소개, 편의시설, 주차) and the list frame with names, badges and the
  word 광고 per ad item. Two of three category runs read the list with `extract`.
- **I** (ads only as a sibling button): `- listitem ad` and the summary names of interactive mode
  are there (4 results in 2 tasks).
- Not seen again in these runs, so not judged: A, H, 2-5, D, G, P, F, L, Q, K, T1, T3, T4.

### Blocked and loads, measured runs

| site | tool | runs | blocked | what came back |
|---|---|---|---|---|
| www.gmarket.co.kr | budeul-browser | 1 | 1 | Cloudflare check, with the M2 `[note]` |
| www.gmarket.co.kr | agent-browser | 1 | 0 | result list (M2) |
| search.shopping.naver.com and stores | budeul-browser, prepared profile | 4 | 0 | ordinary pages, no `[note]`, no CAPTCHA |

Loads (documents, from the records; agent-browser counts address changes, an upper bound):

| site | probe 15:12-15:16 | runs | when |
|---|---|---|---|
| Naver Shopping (search, catalog popup, store popups) | 5 documents and 3 in-page filter changes | 7 (search 5, brand.naver.com 1, smartstore.naver.com 1) | runs 16:17-16:22, 61 min after the probe's last load |
| www.yes24.com | - | budeul-browser 9 (15:22-15:31), agent-browser up to 19 (15:41-15:51) | **over the 20 an hour of the rules** (up to 28 in 30 minutes); see NOTES |
| www.gmarket.co.kr | - | budeul-browser 2 (15:31), agent-browser 2 (15:52) | |
| map.naver.com | - | budeul-browser 12 documents, agent-browser up to 36 address changes | not a shopping site |

Naver Shopping over the day: the coordinator's 2, the morning probe 1, the trial 1, this probe 5
(+3 in-page), the runs 7.

### M6. `observe: "full"` on `act` (low, reruns on `:m4`)

All three runs of `fixture-sign-in-no-help` (17:15) began with
`act {"steps": [{"do": "goto", ...}], "observe": "full"}` and got
``invalid_argument: unknown variant `full`, expected one of `viewport`, `interactive`, `none` ``;
each retried with
`interactive` at once. `snapshot` has a `full` mode, `act` has not; the model carried it over.
One wasted call per run. Accepting `full` on `act`, or naming `snapshot` in the error, would
save it.
