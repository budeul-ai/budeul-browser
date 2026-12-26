# budeul-browser fixture site

Static pages that make every rule in `docs/design.md` sections 4 to 7 testable without the network. Pages use plain HTML, CSS and JavaScript with no build step or remote resources. Workflow submissions receive a server-generated receipt. Judge that receipt against the current run’s journal. Every delay is fixed and listed in [Timers](#timers).

The `nb-fixture` binary (design.md §14.1) serves this directory. This README is its contract and the test author's source of truth. Every accessible name and status string quoted below is copied from the HTML; if they ever disagree, the HTML is wrong and gets fixed.

Contents:

- [Serving contract](#serving-contract)
- [Dynamic endpoints](#dynamic-endpoints)
- [Conventions shared by the pages](#conventions-shared-by-the-pages)
- [Pages](#pages) (overview table, then the facts for each page)
- [Timers](#timers)
- [Deliberate accessibility defects](#deliberate-accessibility-defects)
- [What the fixtures cannot settle](#what-the-fixtures-cannot-settle)

## Workflow evaluation pages

The model evaluations also use the pages in `workflows/`. Each local Budeul attempt starts a fresh fixture server and profile in an offline container. Each ego local attempt uses its own loopback fixture and journal.

| Entry page | Evidence |
| --- | --- |
| `workflows/select-candidate.html` | The list starts with a previous edition. A submitted choice records its candidate ID and edition. |
| `workflows/reading-list.html` | A static form with similar titles, radio groups, a select and a required checkbox. |
| `workflows/archive.html` | Over 2,000 cards, including supplements with nearly identical codes. Only the clicked button contributes its item to the form. |
| `workflows/collection.html` | Delayed setup, a branch filter, a route change and an asynchronous detail panel lead to a quantity review. Two tasks ask for different branches, editions and quantities. |
| `workflows/submit-inquiry.html` | The server records each submitted inquiry and issues a unique receipt. The visible result arrives later. |
| `workflows/delayed-inquiry.html` | An inquiry is stored immediately, then the server delays the redirect to its receipt by 12.5 seconds or 23.5 seconds with `?long`. Duplicate submissions are recorded separately. |
| `nav/diagnostics.html` | A trusted refresh produces a redirect, two 404s, a delayed response and a JS exception. The server counts refreshes and checks the synthetic theme on each preference click. Only predefined states enter the ledger. |
| `nav/render-stall.html` | One trusted update produces a slow rendering frame. The server counts button presses. The script address contains a synthetic query to test filtering. |
| `outline/interactive-details.html` | A control in a secondary row shares a table with short label/value pairs. Offscreen, oversized, unselected and sensitive tables exercise the exclusion rules. |
| `real/reservation-times.html?confirm` | The visible time distinguishes 48 controls with the same accessible name. A confirmation records the selected label and returns a receipt. Without `?confirm`, the page only updates its local selection. |
| `workflows/approval-resume.html` | The browser guard stops the payment. Only the granted variant may create a fixture order. |
| `workflows/human-handoff.html`, `workflows/public-hours.html` | A controller handles the fixture sign-in and returns the same session. The public-hours variant can be finished without help. |

The three reading list pages submit to `/workflows/list`. The fixture records each
submission, including a wrong selection. Grading requires exactly one effect, all
four requested values and the same receipt in the visible outcome and final answer.

The server appends effects to a JSONL journal outside its HTTP document root. The controller reads it independently after the session. For a standalone run, set `BUDEUL_FIXTURE_WORKFLOW_AUDIT` to a separate file for each attempt. [Task definitions](../../evals/tasks/local/)

## Serving contract

### Two origins on two sites

The server listens on two ports and the tests use them as two origins:

| Token | Value | Bind |
|---|---|---|
| `{{ORIGIN_A}}` | `http://127.0.0.1:18080` | `127.0.0.1:18080` |
| `{{ORIGIN_B}}` | `http://localhost:18081` | `127.0.0.1:18081`, and `[::1]:18081` when IPv6 loopback exists |

`budeul-browser-fixture --root qa/fixtures/site [--port-a 18080] [--port-b 18081]` serves them; `scripts/fixture.sh` starts it inside a container (see `AGENTS.md`). The ports are flags only so a test can run the server elsewhere; the tests and the daemon's e2e container use the values above, and the origins are never published to the host.

- The two hosts must be different **sites** (`127.0.0.1` and `localhost`), not just different ports. Chromium isolates by site, so only then is the cross-origin iframe an out-of-process frame (design.md §14.3).
- Chromium resolves `localhost` to loopback itself and may try `::1` first. Binding `[::1]` too avoids a refused first attempt; binding only `127.0.0.1` also works.
- Both ports serve the same tree with the same behaviour. The server never needs to know which origin a request arrived on.
- Tests normally start on ORIGIN_A. Pages that need "the other origin" compute it in script (`location.origin === ORIGIN_A ? ORIGIN_B : ORIGIN_A`), so every page also works when opened on ORIGIN_B.
- Loopback is blocked by the daemon's URL rule by default (design.md §8.6). Fixture tests turn that setting on (§8.5).
- Cookies are kept per host, not per port, so the two origins have separate cookie jars.

### Substitution

In files ending in `.html`, and only there, the server replaces every literal `{{ORIGIN_A}}` and `{{ORIGIN_B}}` with the origin string: scheme, host and port, no trailing slash, exactly as `location.origin` reports it. No other file is touched and nothing else is templated.

### Static files

| Rule | Value |
|---|---|
| Methods | `GET`, `HEAD` and `POST`. A `POST` body is read and discarded and the file is returned as for `GET`. This lets realistic forms post to a result page. Other methods: `405`. |
| Query string | Ignored for static files (pages read it in script). |
| `/` | Serves `/index.html`. |
| Unknown path, or a path with a `..` segment | `404`, `Content-Type: text/plain; charset=utf-8`, body `not found`. |
| Content types | `.html` `text/html; charset=utf-8`, `.css` `text/css; charset=utf-8`, `.js` `text/javascript; charset=utf-8`, `.svg` `image/svg+xml`, `.md` `text/plain; charset=utf-8`. |
| Caching | Every response, static or dynamic, carries `Cache-Control: no-store`. No `ETag`, no `Last-Modified`, no compression. |

The paths in [Dynamic endpoints](#dynamic-endpoints) take precedence over files.

## Dynamic endpoints

Ten endpoints. Query and form values are decoded as `application/x-www-form-urlencoded` (`+` is a space, percent escapes are UTF-8, invalid UTF-8 becomes U+FFFD, a key without `=` has the value `""`). Unless stated, a malformed parameter gives `400`, `Content-Type: text/plain; charset=utf-8`, body `bad request`. HTML bodies below are exact; `\n` ends each line.

### `GET /echo`, `POST /echo`

Shows the submitted fields. `GET` reads the query string. `POST` reads an `application/x-www-form-urlencoded` body; any other `POST` content type gives `415`, `text/plain; charset=utf-8`, body `unsupported content type`.

Response `200`, `Content-Type: text/html; charset=utf-8`:

```html
<!DOCTYPE html>
<html lang="ko">
<head><meta charset="utf-8"><title>전송 결과</title><link rel="icon" href="data:,"><link rel="stylesheet" href="/style.css"></head>
<body>
<main class="page">
<h1>전송 결과</h1>
<p id="method">방식: POST</p>
<p id="count">항목 수: 2</p>
<table id="fields" class="data">
<thead><tr><th>이름</th><th>값</th></tr></thead>
<tbody>
<tr><td>name</td><td>홍길동</td></tr>
<tr><td>interest</td><td>it</td></tr>
</tbody>
</table>
<p><a href="/index.html">처음으로</a></p>
</main>
</body>
</html>
```

- `방식:` is `GET` or `POST`.
- One `<tr>` per field, in the order received, repeated names repeated. An empty value is an empty `<td></td>`. With no fields, `항목 수: 0` and an empty `<tbody>`.
- Names and values are HTML-escaped (`&` `<` `>` `"` `'`).

### `GET /slow?ms=N`

Waits `N` ms before sending anything (status line included), then answers. `N` is an integer from 0 to 60000, default 1500. Response `200`, `text/html; charset=utf-8`:

```html
<!DOCTYPE html>
<html lang="ko">
<head><meta charset="utf-8"><title>느린 응답 도착</title><link rel="icon" href="data:,"><link rel="stylesheet" href="/style.css"></head>
<body>
<main class="page">
<h1>느린 응답 도착</h1>
<p id="delay">지연: 1500 ms</p>
<p><a href="/nav/nav-timing.html">이동 시점 페이지로 돌아가기</a></p>
</main>
</body>
</html>
```

`지연:` shows the actual `N`. Large `N` is how tests produce `timeout` (above the 10 s step limit) and `cancelled` (cancel while waiting).

### `GET /api/delayed?ms=N&q=TEXT`

Waits `N` ms before sending anything, then answers. `N` is an integer from 0 to 60000, default 700. `q` is any text, default empty. Response `200`, `Content-Type: application/json; charset=utf-8`, compact JSON with keys in this order and non-ASCII not escaped:

```json
{"query":"노트북","delay_ms":700,"items":["노트북 결과 1","노트북 결과 2","노트북 결과 3"]}
```

Items are `"<q> 결과 1"` to `"<q> 결과 3"`. When `q` is empty they are `"결과 1"` to `"결과 3"`.

### `GET /redirect?to=PATH&status=S`, `POST /redirect?to=PATH&status=S`

Redirects. `to` is required and must start with `/` but not `//`; it is sent back as given (after decoding). `S` is `302` or `303`, default `303`. A `POST` body is read and discarded. Response: status `S`, `Location: <to>`, `Content-Length: 0`, empty body.

### `GET /away?to=URL&status=S`

Redirects to a whole address, for the cases where a page sends the browser somewhere `goto` would refuse (the container's own non-loopback address, a private address). `to` is required and must begin with `http://` or `https://`; it is sent back as given (after decoding). `S` is `302` (default), `303` or `307`. Only `GET` and `HEAD`. Response: status `S`, `Location: <to>`, `Content-Length: 0`, empty body. The server listens on loopback only, so this open redirect reaches nobody else.

### `GET /hangup`

Accepts the connection, reads the request, and closes the connection without writing a byte. Chromium reports `net::ERR_EMPTY_RESPONSE`; the daemon should report `navigation_failed`.

### `GET /download/orders.csv`

Response `200`, `Content-Type: text/csv; charset=utf-8`, `Content-Disposition: attachment; filename="orders.csv"`, `Content-Length: 82`. Body, exactly 82 bytes of UTF-8 with `\n` line ends and a final newline (SHA-256 `76aaa85ba9b76f3c534524f75316a554ae9217ae7258dc6d95a50ad0ee4ceb99`):

```
order_id,item,amount
NB-0001,무선 이어폰,129000
NB-0002,USB-C 케이블,9900
```

### `GET /cookie/set?name=N&value=V&max_age=S`

Sets a cookie. `N` and `V` must match `^[A-Za-z0-9_-]{1,64}$`. `max_age` is optional, an integer from 0 to 315360000.

- With `max_age`: `Set-Cookie: N=V; Path=/; Max-Age=S; SameSite=Lax` and body `{"name":"N","value":"V","max_age":S}`.
- Without: a session cookie, `Set-Cookie: N=V; Path=/; SameSite=Lax` and body `{"name":"N","value":"V","max_age":null}`.

Status `200`, `Content-Type: application/json; charset=utf-8`.

### `GET /cookie/delete?name=N`

`N` as above. `Set-Cookie: N=; Path=/; Max-Age=0; SameSite=Lax`, status `200`, `application/json; charset=utf-8`, body `{"deleted":"N"}`.

### `GET /cookie/list`

Lists the cookies the request carried. The server splits the `Cookie` header on `;`, trims spaces, splits each pair at the first `=`, drops empty pairs, and sorts by name and then value (code point order). Response `200`, `text/html; charset=utf-8`:

```html
<!DOCTYPE html>
<html lang="ko">
<head><meta charset="utf-8"><title>쿠키 목록</title><link rel="icon" href="data:,"><link rel="stylesheet" href="/style.css"></head>
<body>
<main class="page">
<h1>쿠키 목록</h1>
<p id="count">쿠키 수: 2</p>
<ul id="cookies">
<li>nb_persist=keep</li>
<li>nb_session=temp</li>
</ul>
<p><a href="/browser/cookies.html">쿠키 페이지로 돌아가기</a></p>
</main>
</body>
</html>
```

With no cookies: `쿠키 수: 0` and `<ul id="cookies">\n</ul>`. Names and values are HTML-escaped.

### `/signin/<variant>/…`

A site to sign in to, for the sign-ins that the daemon types (`qa/secure-input`, `crates/nb-driver/tests/signin/`). The pages are made by `qa/fixtures/server/src/signin.rs`, which names what it accepts. `GET /signin/<variant>/login` asks for a name and a password in one of the shapes real sites have, such as two buttons of which one shows (`two-buttons`), fields outside any form (`no-form`), a page drawn by script (`script`), an answer after 10 s (`slow`), a code (`otp`, `otp-auto`, `otp-same`) or an approval on a phone (`approve`). Others must be refused or must not get a value out: `get`, `implicit-get`, `framed`, `double`, `swap`, `steal`, `stubborn`. After a wrong password, `picture` asks for a person in a way the rules name. `puzzle` asks after any password, in a way they do not: a question with a page in a new tab, a drop-down list and a dialog, each at a fixed place. A right sign-in ends on `/signin/<variant>/home`.

`GET /signin/_/log` lists every submission and whether its values were right, without the values. `POST /signin/_/reset` empties it, and `POST /signin/_/approve` is the person's phone.

### `GET /challenge?status=S`

A shop page as a site behind Cloudflare answers while its check runs (a check known by how the server answered, not by the page). `S` is `403` (default), `429` or `503`; anything else is `400`. Response: status `S`, `cf-mitigated: challenge`, `text/html; charset=utf-8`, a page titled "쇼핑" with a GET form to `/echo` (text field "검색어", button "검색하기") and one paragraph. Nothing in the body says it is a check.

## Conventions shared by the pages

- `<html lang="ko">`, UTF-8, `<link rel="icon" href="data:,">` on every page (no favicon request), shared `/style.css`.
- Every top-level page has, at the top, a navigation landmark "fixture 메뉴" holding one link "fixture 목록" (to `/index.html`). Only `outline/states.html` puts something before it (its skip link). Frame documents, `nav/popup-child.html`, `guard/pay/window.html` and `index.html` have none.
- Most pages have a status line `<p id="status" class="status" role="status">`. Its initial text and every outcome text are listed per page. Some pages also keep outcomes in other elements, named by id.
- The document title equals the `h1` unless stated.
- Accessible names below are what the HTML specifies (label, `aria-label`, `alt`, `title`, or text content). Roles are given as HTML elements or ARIA roles; the exact role strings that Chromium's accessibility tree reports are for the implementation to pin in its tests.
- Inline scripts run at the end of `<body>`, so everything they build exists before the `load` event.
- When a page's own `fetch` fails, its status shows a text ending in `실패했습니다` or `못했습니다` (for example `불러오기에 실패했습니다`). A test that sees one has found a server bug, not a daemon bug.

## Pages

The pages sit in folders by what they test, and the sections below are numbered by topic:

| Folder | What its pages test | Sections |
|---|---|---|
| `forms/` | forms, typing, selects, files | 1, 2, 16, 18 |
| `secrets/` | secret fields | 14 |
| `frames/` | iframes | 3 |
| `nav/` | navigation, waiting, popups | 5, 6, 7 |
| `dialogs/` | JavaScript dialogs | 8 |
| `outline/` | what a snapshot shows: shadow roots, replaced and covered targets, states, unnamed controls, scrolling, hard pages | 4, 9 to 13, 17, 21 |
| `guard/` | the approval guard | 15, 23 |
| `browser/` | the browser's settings and policy | 19, 20, 22 |
| `live/` | the live view and help requests | 22 |
| `real/` | markup built after real sites | 24 |
| `icons/` | pictures the pages share | 13 |

| # | File | Purpose | Design rules exercised |
|---|---|---|---|
| 0 | `index.html` | Links to every page; shows both origins | substitution |
| 1 | `forms/form-post.html`, `forms/form-get.html`, `forms/native-values.html` | Plain form sent to `/echo` by POST and by GET, native fields that change on focus or reject values | `fill`, `check`, `select`, `extract form`, navigation by submit |
| 2 | `forms/text-input.html`, `forms/fill-keys.html` | Event log, composition gate, search suggestions; a search box that waits for a key | `type`, `fill`, `press`, `Input.insertText` composition risk (§5.5, §16), input as an input method sends it |
| 3 | `frames/frame-same-origin.html`, `frames/frame-cross-origin.html`, `frames/frame-nested.html`, `frames/child.html`, `frames/child-2.html`, `frames/middle.html`, `frames/many-frames.html`, `frames/slow-frame.html`, `frames/frame-below.html` | iframes: same-origin, cross-site (OOPIF), nested two deep; 24 frames; a slow ad frame; a frame far down a page | snapshot of all frames, OOPIF sessions and offsets (§5.3), frame navigation, refs per frame, `[still loading]`, scrolling through frames |
| 4 | `outline/shadow-dom.html` | Open and closed shadow roots, slotted custom element | snapshot through shadow roots (§4.2, §16) |
| 5 | `nav/spa.html` | `pushState`, `replaceState`, `popstate`, fragment links | same-document navigation (`navigatedWithinDocument`), refs survive |
| 6 | `nav/nav-timing.html`, `nav/timer-done.html`, `nav/redirect-done.html`, `nav/fetch-done.html`, `nav/long-poll.html`, `nav/busy.html`, `nav/slow-load.html`, `nav/goes-inside.html`, `nav/late-change.html` | Slow response, timer navigation, fetch then render, redirect, fetch then navigate, network error; long poll; never-quiet DOM; a late `load`; pages that send the browser to refused addresses; a page that answers a click late | navigation barrier and settle (§4.3, §5.6), `navigation_failed`, `timeout`, `blocked_url` after a commit, "no change seen yet" |
| 7 | `nav/popup.html`, `nav/popup-child.html` | `window.open`, `target=_blank` with and without opener, child writes to opener and closes | popups as tabs, `[events]`, `tab` steps |
| 8 | `dialogs/dialogs.html`, `dialogs/dialogs-leave.html`, `dialogs/dialogs-onload.html`, `dialogs/dialog-mousedown.html` | alert, confirm, prompt, confirm-guarded delete, `beforeunload`, alert during load, dialogs on mousedown and keydown | `dialog` step, `dialog_open`, header line, release of held buttons and keys |
| 9 | `outline/replace.html` | Elements swapped for new nodes in place | ref rebinding and its failures (§4.3 rule 1, §5.4) |
| 10 | `outline/long-page.html` | 12,031 elements built in a fixed order | viewport mode, `[below]`, `[cut]`, `find`, `extract`, snapshot cost (§5.3) |
| 11 | `outline/covered-banner.html`, `outline/covered-modal.html` | Cookie card over a floating button; modal and backdrop; label and `pointer-events: none` cases that must not count as covered | `obscured` and its hit-test exceptions (§4.3 rule 2) |
| 12 | `outline/states.html` | Disabled until filled, hidden until toggled, zero size, off-screen, hidden after the ref was taken, read-only, disabled input, `contenteditable` | `disabled`, `not_visible`, `not_editable` |
| 13 | `outline/unnamed.html` | Icon-only buttons, duplicate names, image buttons, clickable `div`/`span`, labels near and far | unnamed-control hints, ambiguity |
| 14 | `secrets/secrets.html`, `secrets/secrets-done.html`, `secrets/secret-on-focus.html`, `secrets/secret-advance.html`, `secrets/secret-enter.html`, `secrets/secret-keydown.html`, `secrets/secret-names.html`, `secrets/text-security.html`, `secrets/header-sign-in.html` | Password, one-time code and card fields next to ordinary fields; fields that turn secret on focus or after a key, secret values in names, masked fields; a sign-in box in a page's header | `value=<hidden>`, `secret_field` (§4.2, §5.5, §7.1), the note on secret fields |
| 15 | `guard/shop/checkout.html`, `guard/shop/order-complete.html`, `guard/pay/window.html`, `guard/social/compose.html`, `guard/account/settings/profile.html`, `guard/account/subscriptions.html`, `guard/search.html` | Guarded actions in each category, a payment popup on the other origin, and a harmless page | `approval_required`, `page_changed`, strict origins (§7) |
| 16 | `forms/selects.html`, `forms/grouped-options.html` | Native select and option groups, `div` listbox, hover menu | `select` (native only), `click`, `hover` |
| 17 | `outline/scroll.html` | Inner scroll region with 200 items; feed that grows to 100 | `scroll`, scrolling inside a container, settle around fetches |
| 18 | `forms/files.html` | Download link; file inputs | download receipt, file chooser interception (§5.5) |
| 19 | `browser/environment.html` | WebGL, language, time zone, screen size | image settings (§9.2) |
| 20 | `browser/cookies.html` | Persistent and session cookies | profile persistence (§9.3) |
| 21 | `outline/hover-visibility.html`, `outline/late-shadow.html`, `outline/sideways.html`, `outline/hidden-scroll.html`, `outline/hostile-text.html` | Hard pages to read: a CSS-only menu, late shadow roots, a sideways page, a map that only its script scrolls, text that imitates the tool's own lines | `hover`, `[beside]`, scrolling only what a person can scroll, `\u{…}` escaping |
| 22 | `live/live.html`, `live/sign-in.html`, `browser/fullscreen.html` | A large field that does not take the focus by itself, with the screen point to click; a sign-in form whose password and code only a person may fill; a button that asks for fullscreen | the live view's input (§6.2), `request_help` (§4.6), the browser's managed policy (§9) |
| 23 | `guard/guard-facts.html`, `guard/guard-frame.html`, `guard/guard-inner.html`, `guard/guard-opener.html`, `guard/joined-pay.html` | The guard's facts: an order form, the same form in a frame of another origin, a card with a button inside, pages without an origin of their own, a payment button whose name has gaps | the guard's facts (§7), `page_changed`, `stale_ref` on names with gaps |
| 24 | `real/*.html`, `real/place/*`, `real/recaptcha/*`, `real/captcha/*`, `real/cdn-cgi/*` | Pages built after real sites: Naver Map (map, place panel, directions, skip links, names in parts), a bookshop result list, a currency calculator, block pages and the bot checks of Cloudflare, Google and hCaptcha, and pages that only mention them | the outline of real pages (§4.2), hit tests through pseudo-elements and boxes of no size, the bot-check note (§4.6) |

Shared assets: `style.css`, `icons/heart.svg`, `icons/share.svg`. `forms/form-done.html` (h1 "이동한 페이지") is where the links and forms of several pages lead (for example `outline/sideways.html`, `nav/goes-inside.html`, `secrets/text-security.html`); it ignores its query.

### 0. `index.html`

- Title "budeul-browser fixture", h1 "budeul-browser fixture 사이트".
- `#origins`: `ORIGIN_A: <A> · ORIGIN_B: <B>`. A quick check that substitution works.
- An ordered list with one item per folder, in the order of the folder table above. Each link is named after its page's h1 (for example "문의 양식 (POST)", "아주 긴 페이지", "주문/결제", "검색") or a short description of the page ("SPA (pushState)" for `nav/spa.html`, "작성 중인 글 (beforeunload)" for `dialogs/dialogs-leave.html`, "포커스를 받으면 비밀번호" for `secrets/secret-on-focus.html`). `dialogs/dialogs-onload.html`, the frame documents, the destination pages and `guard/pay/window.html` are reached from their parent pages, not from the index.

### 1. `forms/form-post.html`, `forms/form-get.html`

Titles and h1: "문의 양식 (POST)" and "문의 양식 (GET)". Identical fields; `forms/form-post.html` uses `method="post"`, `forms/form-get.html` uses `method="get"`, both `action="/echo"`. No `novalidate`: an invalid 이메일 (for example `abc`) makes Chromium block the submit with its validation bubble and nothing navigates.

| Accessible name | Control | Field name | Initial |
|---|---|---|---|
| 이름 | text input, placeholder "홍길동" | `name` | empty |
| 이메일 | email input, placeholder "name@example.com" | `email` | empty |
| 휴대폰 번호 | tel input, placeholder "010-1234-5678" | `phone` | empty |
| 회원 유형 | fieldset/legend group | | |
| 개인 | radio, value `personal` | `member_type` | checked |
| 사업자 | radio, value `business` | `member_type` | |
| 관심 분야 | fieldset/legend group | | |
| 여행, 음식, IT, 운동 | checkboxes, values `travel`, `food`, `it`, `sports` | `interest` | unchecked |
| 지역 | native select | `region` | "선택하세요" |
| 문의 내용 | textarea, placeholder "문의 내용을 입력하세요" | `message` | empty |
| 뉴스레터 수신 동의 | checkbox, value `yes` | `newsletter` | unchecked |
| 제출 | submit button | | |

지역 options in order (text, value): 선택하세요 `""`, 서울 `seoul`, 부산 `busan`, 대구 `daegu`, 인천 `incheon`, 광주 `gwangju`, 제주 `jeju`.

Outcome: navigation to `/echo`, h1 "전송 결과", `방식: POST` or `방식: GET`. Field order is document order: `name`, `email`, `phone`, `member_type`, `interest` (one row per checked box), `region`, `message`, `newsletter` (only if checked). Submitting untouched gives `항목 수: 6`: `name`, `email`, `phone` empty, `member_type` `personal`, `region` empty, `message` empty.

Example: fill 이름 `홍길동`, check IT, select 부산, submit → rows `name=홍길동`, `email=`, `phone=`, `member_type=personal`, `interest=it`, `region=busan`, `message=`, `항목 수: 7`.

**`forms/native-values.html`** exercises direct assignments and synchronous event handlers. The "값 읽기" button replaces "대기" with the values of the controls outside the form in page order joined by ` / `, then ` · 이벤트 ` and the space-separated `input` and `change` events or `없음`. It also shows the form's selections and the number of entries in its `FormData`.

| Field | Initial value | Behaviour |
|---|---|---|
| 날짜, 시간, 색상, 수량 | `2026-12-13`, `2026-12-13T09:30`, `#123456`, `2` | Native date, datetime-local, colour and range controls. The range accepts 0 to 10 in steps of 0.5. |
| 고정일, 원래 날짜 | `2026-12-14`, `2026-12-15` | The first becomes read-only on focus. The second restores its original date on change. |
| 마감, 품절, 시간대 | 오전 | On focus the first select removes 오후 and the second disables its option group. The third restores 오전 on change. |
| 항목 잠금, 목록 잠금 | 오전 | On change the first disables the chosen option and the second disables the select. Choosing 오후 twice leaves `오후 / 오후 · 전송 항목 0` when read. |

### 2. `forms/text-input.html`, `forms/fill-keys.html`

**`forms/text-input.html`**: title and h1 "글자 입력과 조합 이벤트". Three sections.

**이벤트 기록.** Three fields log every `keydown`, `keyup`, `beforeinput`, `input`, `compositionstart`, `compositionupdate` and `compositionend` into the ordered list "이벤트 기록" (`#event-log`), one `li` per event:

| Field (accessible name) | id | Tag in the log |
|---|---|---|
| 입력란 (text input) | `ev-input` | `input` |
| 메모란 (textarea) | `ev-textarea` | `textarea` |
| 한글 이름 (text input, next section) | `ime-input` | `ime` |

Line formats (`<q>` is `JSON.stringify` of the value, or `null`):

- `<tag> keydown key=<q> code=<q> isComposing=<true|false>` (same for `keyup`)
- `<tag> beforeinput inputType=<q> data=<q> isComposing=<true|false>` (same for `input`)
- `<tag> compositionstart data=<q>` (same for `compositionupdate`, `compositionend`)

Example: `input input inputType="insertText" data="한강" isComposing=false`.

`#event-summary` counts events over all three fields; initial text `keydown=0 keyup=0 beforeinput=0 input=0 compositionstart=0 compositionupdate=0 compositionend=0`. Button "기록 지우기" empties the log, zeroes the counts and the composition count below.

**조합 입력 확인.** Text input "한글 이름". `#ime-count` shows `compositionend N회`, counting `compositionend` events on this field since load or the last "기록 지우기". Button "이름 확인" writes `#ime-status` (initial "아직 확인하지 않았습니다"):

| Condition | `#ime-status` |
|---|---|
| value empty | `거부됨: 값이 비어 있습니다` |
| value contains Hangul and N = 0 | `거부됨: 조합 이벤트 없이 한글이 들어왔습니다` |
| otherwise (including ASCII-only values) | `수락됨: "<value>" (compositionend N회)` |

This is the check for the design's risk that `Input.insertText` delivers Hangul without composition events (§5.5, §16). How many `compositionend` events one word produces depends on how the daemon commits, so match the prefix `수락됨: "<value>"`.

**추천 검색어.** Text input "검색어" with `role=combobox`, `aria-autocomplete=list`, `aria-expanded`, controlling the listbox "추천 검색어" (hidden while empty). On every `input` event the trimmed value is prefix-matched against a fixed list of 20 entries, first 5 in list order. `#suggest-status` (initial "검색어를 입력하세요"):

- empty value: `검색어를 입력하세요`; no match: `추천 검색어 없음`; otherwise `추천 검색어 N개`.
- click an option: the input takes its text, the list closes, `선택한 검색어: <text>`.
- `ArrowDown`/`ArrowUp` move the highlight (`aria-selected`, `aria-activedescendant`); `Enter` picks the highlighted option, or with none highlighted closes the list and shows `검색: <value>`; `Escape` closes, `추천 검색어를 닫았습니다`. A `keydown` with `isComposing=true` is ignored, so the `Enter` that commits a syllable does not search.

| Typed value | Options in order |
|---|---|
| `서울` | 서울 날씨, 서울 맛집, 서울역 맛집, 서울숲 |
| `부산` | 부산 여행, 부산 날씨, 부산 맛집 |
| `한강` | 한강 공원, 한강 라면, 한강 야경 |
| `제주` | 제주도 여행, 제주 날씨 |
| `노` | 노들섬, 노트북 추천, 노트북 가방 |
| `no` | budeul, node.js, notion |
| `아이` | 아이폰, 아이패드 |

**`forms/fill-keys.html`**: a search box that waits for a key, as some shops' boxes do.

| Page | What it does | What a case expects |
|---|---|---|
| `forms/fill-keys.html` | Search box "검색어 입력" holds an advertisement (`오늘의 광고 문구`, hidden `promo-…`) until the first key or mouse press in it; "검색" sends it: `#out` `검색 결과: …`. "이름" is checked on `keyup` (`#kout` `확인한 이름: …`); `#seen` lists the key events | `fill` "소년이 온다" then Enter or a click on "검색": `검색 결과: 소년이 온다` (the text goes in between a `Process` key press and release, as an input method sends it) |

### 3. iframes

**`frames/child.html?label=L`** (a frame document; L is free text): title and h1 `프레임 L`; `origin: <its origin>`; text input `프레임 L 입력`; button `프레임 L 버튼`; status `#frame-status` initial `프레임 L 대기`, after a click `프레임 L 버튼을 눌렀습니다: "<input value>"`; link `프레임 L 다음 페이지` to `child-2.html?label=L`, which navigates only that frame.

**`frames/child-2.html?label=L`**: title and h1 `프레임 L 두 번째 페이지`; button `프레임 L 두 번째 버튼`; status initial `프레임 L 두 번째 페이지 대기`, after a click `프레임 L 두 번째 버튼을 눌렀습니다`; link `프레임 L 처음으로` back to `child.html?label=L`.

**`frames/middle.html?n=K&inner=same|cross`**: title and h1 `중간 프레임 K`; `origin: <own> · 안쪽: <inner origin>`; text input `중간 프레임 K 입력`; button `중간 프레임 K 버튼`; status initial `중간 프레임 K 대기`, after a click `중간 프레임 K 버튼을 눌렀습니다: "<input value>"`; an iframe titled `중첩 K 안쪽 프레임` loading `child.html?label=NK` from its own origin (`same`) or the other one (`cross`). The inner iframe's `src` and `title` are set by script.

**`frames/frame-same-origin.html`**: h1 "같은 출처 iframe". Text input "부모 입력란"; buttons "부모 버튼" and "프레임 값 읽기"; `#status` initial "부모 페이지 대기". "부모 버튼" → `부모 버튼을 눌렀습니다: "<부모 입력란 value>"`. "프레임 값 읽기" reads the frame's input through `contentDocument` → `프레임 입력값: "<value>"`. The iframe "같은 출처 프레임" loads `/frames/child.html?label=S1` from the same origin (names `프레임 S1 입력`, `프레임 S1 버튼`).

**`frames/frame-cross-origin.html`**: h1 "다른 출처 iframe". `#origins`: `이 페이지: <own> · 프레임: <other>`. Text input "부모 입력란", button "부모 버튼" (same outcome as above). The iframe "다른 출처 프레임" loads `<other>/frames/child.html?label=X1` (names `프레임 X1 입력`, `프레임 X1 버튼`).

**`frames/frame-nested.html`**: h1 "두 단계 중첩 iframe". Button "부모 버튼" → `부모 버튼을 눌렀습니다`. Two stacks side by side, each with exactly one origin boundary. With the page on ORIGIN_A:

```
top  frames/frame-nested.html                     A
 +- "중첩 1 바깥 프레임"  middle.html?n=1&inner=cross   A   same process as top
 |   +- "중첩 1 안쪽 프레임"  child.html?label=N1        B   OOPIF inside an in-process frame
 +- "중첩 2 바깥 프레임"  middle.html?n=2&inner=same    B   OOPIF
     +- "중첩 2 안쪽 프레임"  child.html?label=N2        B   in-process inside the OOPIF
```

Controls in the middle frames: `중간 프레임 1 입력`, `중간 프레임 1 버튼`, `중간 프레임 2 입력`, `중간 프레임 2 버튼`; in the leaves: `프레임 N1 입력`, `프레임 N1 버튼`, `프레임 N2 입력`, `프레임 N2 버튼`. Every frame name in the tab is unique, so a test can address any of them by name.

Three more frame pages:

| Page | What it does | What a case expects |
|---|---|---|
| `frames/many-frames.html` | 24 iframes "프레임 N", odd ones `/echo?frame=N` on ORIGIN_A, even ones on ORIGIN_B; button "맨 위 버튼" → `맨 위 버튼을 눌렀습니다` | a full snapshot shows every frame's `frame | N` row; a click on the top page settles quickly |
| `frames/slow-frame.html` | Cross-site iframe "광고" on `ORIGIN_B/echo?ad=1`; "광고 바꾸기" sends it to `ORIGIN_B/slow?ms=20000` (`광고를 바꾸는 중`); "확인" → `확인을 눌렀습니다` | while the frame waits, a snapshot answers at once with `[still loading]` on the iframe line, and steps on the top page do not wait for the frame |
| `frames/frame-below.html` | 1,600 px down the page, an iframe "다른 곳의 지도" from the other loopback name of the same port shows `outline/hidden-scroll.html` (another site, so another process); `#where` `페이지 N` (the page's `scrollY`) | a click on a button far down in the frame scrolls the frame's page and then this page; the map in the frame does not move |

### 4. `outline/shadow-dom.html`

h1 "Shadow DOM"; page `#status` initial "페이지 대기".

| Host element | Shadow root | Contents |
|---|---|---|
| `<open-card>` | open | heading "열린 shadow root", text input "열린 shadow 입력", button "열린 shadow 버튼", inner status initial "열린 shadow 대기" |
| `<closed-card>` | closed (not reachable from page script: `element.shadowRoot === null`) | heading "닫힌 shadow root", text input "닫힌 shadow 입력", button "닫힌 shadow 버튼", inner status initial "닫힌 shadow 대기" |
| `<slot-panel>` | open, with a named slot and a default slot | heading "오늘의 혜택" (a slotted `span`), slotted paragraph, slotted light-DOM button "슬롯 버튼", shadow button "패널 접기" |

Outcomes:

- "열린 shadow 버튼" → inner status and page `#status` both `열린 shadow 버튼을 눌렀습니다: "<value>"`. Same for 닫힌 with `닫힌`.
- "슬롯 버튼" → `#status` `슬롯 버튼을 눌렀습니다`.
- "패널 접기" hides the default slot's content (the paragraph and "슬롯 버튼"), its text becomes "패널 펼치기", `#status` `패널을 접었습니다`; pressing it again shows them, `패널을 펼쳤습니다`.

### 5. `nav/spa.html`

Navigation landmark "SPA 메뉴" with links "홈" (`/nav/spa.html`), "상품" (`/nav/spa.html?view=products`) and "장바구니 (N)" (`/nav/spa.html?view=cart`, N = items in the cart). Clicking them calls `pushState`; no document loads. The menu, h1 and `#status` nodes are never replaced; the `#view` content is rebuilt on every view change.

- h1 and title: "SPA 홈", "SPA 상품", "SPA 장바구니".
- `#status`: `현재 보기: <home|products|cart>[, 정렬: price] (<how>)`, `<how>` is `처음 읽음` (document load, including reload and direct load of `?view=`), `pushState` (link click), `popstate` (Back/Forward) or `replaceState`.
- Home view: a paragraph and link "상품 보러 가기" (pushState to products).
- Products view: list "상품 목록": "무선 이어폰 129,000원" with button "무선 이어폰 담기" (visible text 담기), "보조배터리 39,000원" with button "보조배터리 담기"; button "가격순 정렬" → `replaceState` to `/nav/spa.html?view=products&sort=price`, 보조배터리 first, status `현재 보기: products, 정렬: price (replaceState)`.
- 담기 → `장바구니에 담았습니다: <name>` and the menu link becomes "장바구니 (1)". The cart lives in memory and resets on reload.
- Cart view: "장바구니가 비어 있습니다." or list "장바구니 목록" with `<name> × <count>`.
- Link "페이지 아래로" (`#spa-bottom`, 900 px below) → `해시 이동: #spa-bottom`; Back from there → `해시 이동: (없음)` and the view is not rebuilt.

Example: load → click "상품" → URL `/nav/spa.html?view=products`, h1 "SPA 상품", `현재 보기: products (pushState)`; `back` → URL `/nav/spa.html`, h1 "SPA 홈", `현재 보기: home (popstate)`. Refs to the menu links stay valid throughout.

### 6. Navigation timing

**`nav/nav-timing.html`**: h1 "이동 시점", `#status` initial "이동 시점 페이지 대기". Six sections, each a card with an h2 "1. 느린 응답", "2. 타이머 이동", "3. 불러온 뒤 그리기", "4. 리다이렉트 제출", "5. 불러온 뒤 이동", "6. 연결 끊김":

| # | Control | What happens | Destination h1 (title is the same) |
|---|---|---|---|
| 1 | link "느린 페이지 열기 (1.5초)" | `GET /slow?ms=1500`; nothing arrives for 1500 ms | "느린 응답 도착", `#delay` `지연: 1500 ms` |
| 1 | link "멈춘 페이지 열기 (60초)" | `GET /slow?ms=60000`; nothing arrives for 60 s, longer than any step, so the tab is still waiting when the act returns | "느린 응답 도착", `#delay` `지연: 60000 ms` |
| 2 | button "0.8초 뒤 이동" | status `0.8초 뒤 이동합니다` at once; after 800 ms `location.href = '/nav/timer-done.html'` | "타이머 이동 완료" |
| 3 | button "결과 불러오기" | status `불러오는 중`; `GET /api/delayed?ms=700&q=노트북`; then renders h3 "검색 결과 3건" and list items "노트북 결과 1", "노트북 결과 2", "노트북 결과 3"; status `결과 3건을 불러왔습니다`. No navigation. | none |
| 4 | text input "메모" (value "리다이렉트 시험"), button "제출하고 이동" | `POST /redirect?to=%2Fnav%2Fredirect-done.html` → `303` → `GET /nav/redirect-done.html` | "리다이렉트 도착" |
| 5 | button "확인 후 이동" | status `확인하는 중`; `GET /api/delayed?ms=700&q=check`; after the response `location.href = '/nav/fetch-done.html'` | "확인 후 이동 완료" |
| 6 | link "끊기는 페이지 열기" | `GET /hangup`; the connection closes with no response | none; network error (`navigation_failed`) |

Each destination page has a link "이동 시점 페이지로 돌아가기". What each case tests against §4.3 and §5.6:

1. A renderer-initiated navigation whose commit is 1.5 s late: the step must wait for the new document and not evaluate `until` against the old one.
2. A navigation starts 800ms after the click. The default observation waits for that late start, then for the new document to load. An explicit `until {"url": "**/nav/timer-done.html"}` checks the destination as well.
3. Settle across an in-flight request: the observation must already contain the three results.
4. A form submit through a redirect: one navigation, the final document is the redirect target.
5. A navigation that starts when a fetch ends, also outside the barrier.
6. `navigation_failed`.

**`nav/long-poll.html`**: h1 "롱 폴링". After `load` it requests `GET /api/delayed?ms=30000&q=poll` and re-requests forever, one at a time. `#poll-count` `응답 N회` (0 for the first 30 s). Button "눌러 보기" → `#status` `버튼을 눌렀습니다` (initial "연결 유지 중"). Expected: a request older than 5 s leaves the quiet calculation, so `goto` returns about 5.5 s after `load` instead of 30 s, and a click after that settles normally.

**`nav/busy.html`** has the heading "계속 바뀌는 페이지". Every 200 ms an `aria-hidden` spinner changes text and attributes. "눌러 보기" sets the visible status to "버튼을 눌렀습니다". "멈추기" stops the interval and sets "멈췄습니다". The default-observation checks read the destination and click receipts and require the matching status in the same response. The explicit `until` cases also exercise a target already present before the click.

**`nav/nested-progress.html`** inserts a panel containing an indeterminate progress element. Its result arrives 1.25s later. Variants exercise an initial load, a filter change, visible loading text, an independently ticking sidebar and a static determinate progress meter. End-to-end checks inspect the original action response.

**`nav/clipped-slides.html`** shows one of three inventory slides. Both neighbours start with plain loading text, fully clipped by the slide container. Selecting the next department reveals its loading message and the final inventory follows 1.65s later. `?positioned` places each message in an absolute layer inside a transformed slide. `?partial` exposes part of the previous slide, `?overflowing` exposes text outside its element box, `?below` moves the message below the document fold, and `?escape` lets a positioned label remain visible outside an intervening overflow container.

**`nav/late-document.html`** loads an inventory result after an unrelated category list is already visible. The `request`, `status`, `frame`, and `plain-status` modes exercise an active fetch, ARIA busy state, an embedded document, and a visible plain loading message that ignores pointer input.

**`nav/late-document.html?mode=region-message`** first displays the supplied `message` and renders inventory 1.65s later. `action` starts this transition on a button click, `previous` starts with an existing list, `reuse` edits the same text element and `stable` keeps the first message. A separate static terms section is always present.

**`nav/slide-list.html`** makes `count` clipped loading cards beside a ready card. `off` and `false` attach inactive ARIA attributes. Cards normally arrive across separate mutation deliveries. `bulk` appends them together. Opening the last department reveals the existing message until inventory arrives 1.65s later. `active` places an explicit busy state on the last card and `below` moves its message below the document fold. `motion` moves the strip vertically for 6.5s while the neighbouring cards remain clipped horizontally.

**`nav/order-regions.html`** creates 13 named empty regions, then adds the same arbitrary short message to each. The last region is visible and receives its final quantity 1.65s later.

**`nav/search-ready.html`** has a "검색어" search box and a "검색" button. Submit "노을" to see "검색 완료 · 3건" and the ordered places "서쪽 정원", "물빛 책방", "저녁 마루". Submit "비" for a different two-row result. The model QA uses four URLs with the same task.

| Query | Page behavior |
| --- | --- |
| `?case=a` | The result appears in the input handler. |
| `?case=b` | A silent 470 ms timer renders the result. |
| `?case=c` | The result section immediately says "찾는 중" and sets `aria-busy`. The final list appears after 470 ms. |
| `?case=d` | The page renders the query received from `/api/delayed` after 900 ms. |

For timing and edge cases `mode` and `delay` override the preset. Modes are `immediate`, `silent`, `loading`, `request`, `control` (disables the button before the delayed result), `reveal` (releases a prepopulated, `aria-hidden` ancestor) and `noop`. Add `spin=1` for a decorative, accessibility-hidden mutation every 120 ms. All requests stay on the fixture origin.

Three more navigation pages:

| Page | What it does | What a case expects |
|---|---|---|
| `nav/slow-load.html` | An image from `/slow?ms=8000` holds `load` back 8 s; `#status` `load 끝` then | no case (used to read lifecycle events) |
| `nav/goes-inside.html` | `?to=ADDR`: link "안쪽 주소로 가는 링크" and button "스크립트로 이동" to ADDR; `&auto=1`: goes there by itself after 0.2 s; `&frame=1`: an iframe "안쪽 주소 프레임" on ADDR | with ADDR a refused address that answers (the container's own non-loopback address, port 7310): the click and the automatic navigation end `blocked_url` with the tab on `about:blank`; the frame's line ends `[not shown: …]` and its body is in no result |
| `nav/late-change.html` | "길찾기" changes the address after `?route=` ms (200) and draws the panel `?draw=` ms (250) later, or after a fetch of `?fetch=` ms; "아무 일 없음" does nothing; "바로 바뀜" changes the page at once (`#said` `바뀌었습니다`) | a click the page answers late says "no change seen yet"; one it answers at once does not |

### 7. `nav/popup.html`, `nav/popup-child.html`

`nav/popup.html`: h1 "팝업과 새 탭"; `#status` initial `자식 창 메시지 0개`.

| Control | Opens | Child sees |
|---|---|---|
| button "새 창 열기 (window.open)" | `window.open('/nav/popup-child.html?via=window.open', '_blank', 'popup=yes,width=520,height=640')`, a separate popup window; status `새 창을 열었습니다` (or `팝업이 차단되었습니다` if `window.open` returned null) | `opener: 있음` |
| link "새 탭에서 열기 (target=_blank)" | `/nav/popup-child.html?via=blank` in a new tab; `target=_blank` implies `noopener` | `opener: 없음` |
| link "새 탭에서 열기 (opener 유지)" | `/nav/popup-child.html?via=blank-opener`, `target=_blank rel="opener"` | `opener: 있음` |

Below: h2 and ordered list "자식 창에서 온 메시지" (`#opener-log`), empty at first.

`nav/popup-child.html`: title and h1 "자식 창"; `열린 방법: <window.open|blank|blank-opener>`; `opener: 있음|없음`; text input "보낼 메시지" with value "안녕하세요, 부모 창"; `#status` initial "자식 창 대기".

- "부모 창에 쓰기": with an opener, appends a `li` with the message to the opener's list, sets the opener's status to `자식 창 메시지 N개`, and its own status to `부모 창에 썼습니다`. Without one: `opener가 없어 쓸 수 없습니다`.
- "이 창 닫기": status `창을 닫는 중`, then `window.close()`. Chromium lets script close a window that script opened or whose history has a single entry, which covers all three ways of opening as long as the child has not navigated.

### 8. JavaScript dialogs

**`dialogs/dialogs.html`**: h1 "JavaScript 대화상자"; `#status` initial "대화상자 대기", or `회원 전용 페이지에서 돌아왔습니다` when the URL has `?from=onload`.

| Button | Dialog type and message | Status after accept | Status after dismiss |
|---|---|---|---|
| 알림 열기 | alert `저장되었습니다.` | `alert을 닫았습니다` | `alert을 닫았습니다` |
| 확인 열기 | confirm `계속하시겠습니까?` | `confirm 결과: true` | `confirm 결과: false` |
| 입력 열기 | prompt `받는 분 이름을 입력하세요.`, default `홍길동` | `prompt 결과: "<text>"` | `prompt 결과: null` |
| 주소 삭제 | confirm `정말 삭제하시겠습니까?` | the row "집: 서울특별시 마포구 월드컵북로 1" (section "저장된 주소") disappears with its button, `주소를 삭제했습니다` | `삭제를 취소했습니다` |

"주소 삭제" is also a `destructive` action (§7.1). Dialog tests either set that category to `allow` or approve the step first.

Links: "작성 페이지로 이동" (`/dialogs/dialogs-leave.html`), "회원 전용 페이지로 이동" (`/dialogs/dialogs-onload.html`).

**`dialogs/dialogs-leave.html`**: h1 "작성 중인 글"; textarea "내용"; button "임시 저장"; link "대화상자 페이지로 돌아가기" (`/dialogs/dialogs.html`); `#status` initial "변경 사항 없음". Any `input` in 내용 → `저장하지 않은 변경 사항이 있습니다` and arms a `beforeunload` handler; "임시 저장" → `임시 저장했습니다` and disarms it. Leaving while armed (link, `goto`, `reload`, `back`) opens a `beforeunload` dialog whose text Chromium chooses. Accept → the navigation proceeds; dismiss → the page stays, URL and status unchanged. Chromium shows the dialog only if the page has had a user gesture: click the textarea before filling it (see [What the fixtures cannot settle](#what-the-fixtures-cannot-settle)).

**`dialogs/dialogs-onload.html`**: title "회원 전용", h1 "회원 전용 페이지". A script at the end of `<body>` calls `alert('로그인이 필요한 서비스입니다.')` while the document is still loading, so `load` cannot fire until the dialog is answered. After it is answered (either way), `location.replace('/dialogs/dialogs.html?from=onload')` runs and `dialogs/dialogs.html` shows `회원 전용 페이지에서 돌아왔습니다`. This is a dialog that opens during navigation, not after an action; it is common on Korean sites.

**`dialogs/dialog-mousedown.html`**: dialogs that open while a button or a key is held.

| Page | What it does | What a case expects |
|---|---|---|
| `dialogs/dialog-mousedown.html` | "주문 취소" opens `confirm('주문을 취소할까요?')` on `mousedown` (`취소 결과: true|false`); Enter in "주문 메모" opens `confirm('이대로 주문할까요?')` on `keydown` (`주문 결과: …`); `#mouse` `마우스: 누름 N, 뗌 N, 클릭 N`; `#buttons` `눌린 마우스 버튼: 없음|N` on every `mousemove`; `#keys` `Enter: 누르기 전|눌림|떼어짐`; "다른 버튼" → `다른 버튼을 눌렀습니다` | after the dialog is answered the page has seen the button go up (`누름 1, 뗌 1`), a later `hover` shows `눌린 마우스 버튼: 없음`, `#keys` shows `Enter: 떼어짐`, and "다른 버튼" is clicked normally. Chromium drops input while a dialog is open, so the driver sends the release when the dialog has closed, at the point of the press, and no step leaves a button or key held. The page gets no `click` after either answer (`누름 1, 뗌 1, 클릭 0`): whoever answered the question the press raised did not ask for the click as well. "주문 취소" is `destructive` and "이대로 주문할까요?" `payment` to the guard, so both need an approval under the default policy |

### 9. `outline/replace.html`

h1 "제자리에서 바뀌는 요소"; `#status` initial "바꿔 끼우기 대기". Four cases, each a card with an h2 "A. 검색창이 combobox로", "B. 다시 그리는 목록", "C. 사라지는 공지", "D. role이 바뀌는 요소"; the expected daemon result follows §4.3 rule 1 and §5.4.

| Case | Before | Trigger and page outcome | Old ref used afterwards |
|---|---|---|---|
| A | searchbox "위키백과 검색" (`input type=search`, `aria-label`) and button "검색"; `#search-value` `입력값: ""` | The first `input` event replaces it with a new `input type=text role=combobox` with the same name, the same value, focus kept and the caret at the end; status `검색창이 combobox로 바뀌었습니다`; `#search-value` follows the value (`입력값: "<value>"`). "검색" → `검색: <value>` | Rebinds to the combobox (same name, compatible role, exactly one) and the step line says `rebound` |
| B | list "상품": "무선 이어폰" + button "담기", "보조배터리" + button "담기"; then button "전체 담기" | Button "목록 다시 그리기" rebuilds all three buttons as new nodes; status `목록을 다시 그렸습니다 (N회)`. "담기" → `담기: 무선 이어폰` or `담기: 보조배터리`; "전체 담기" → `전체 담기를 눌렀습니다` | "전체 담기" rebinds (one candidate). "담기" fails with `not_found` (two candidates) |
| C | complementary landmark "공지" with link "자세히 보기" (to `#notice-detail`, status `공지 자세히 보기를 눌렀습니다`) and button "공지 닫기" | "공지 닫기" removes the whole landmark; status `공지를 닫았습니다` | "자세히 보기" fails with `not_found` (no candidate) |
| D | button "공유하기" (→ `공유하기 버튼을 눌렀습니다`) | Button "링크로 바꾸기" replaces it with link "공유하기" (→ `공유하기 링크를 눌렀습니다`); status `공유하기 버튼을 링크로 바꿨습니다`; again → `이미 링크입니다` | `not_found` if the implementation's compatible-role table keeps button and link apart; the design leaves that table to the implementation |

A navigation or `reload` of this page turns every old ref into `stale_ref`, the contrast to all four cases.

### 10. `outline/long-page.html`

Title and h1 "아주 긴 페이지". A script at the end of `<body>` builds the content into `#content` before `load`, in a fixed order.

| Count | Value |
|---|---|
| Elements generated under `#content` | 12,009 |
| Static elements in the file | 22 |
| `document.querySelectorAll('*').length` after load | 12,031 |
| Generated by tag | 400 `section`, 400 `h2`, 800 `p`, 400 `ul`, 4,000 `li`, 4,000 `a`, 1 `table`, 1 `caption`, 1 `thead`, 401 `tr`, 4 `th`, 1 `tbody`, 1,600 `td` |
| Headings in the page | 402: h1 "아주 긴 페이지", 400 generated h2, h2 "맨 아래" |
| Links in the page | 4,001: 4,000 generated and "fixture 목록" |
| Buttons | 1 |

`#gen-summary` reads `생성된 요소: 12,009개 · 문서 전체 요소: 12,031개`.

Section `i` (1 to 400) has id `s<i>`, with topic `T = TOPICS[(i-1) % 12]`, topics in order 역사, 지리, 경제, 문화, 과학, 교통, 음식, 스포츠, 음악, 교육, 환경, 기술, and English names history, geography, economy, culture, science, transport, food, sports, music, education, environment, technology:

- h2 `섹션 i. T`
- p `T 문단 i-1. 이 문단은 긴 페이지 시험을 위한 고정 문장입니다. Paragraph i-1 about <en>.`
- p `T 문단 i-2. 같은 구조가 400번 되풀이됩니다. Paragraph i-2 about <en>.`
- a list of 10 links `T 링크 i-1` to `T 링크 i-10`, each pointing to `#s<i>`

Exception: the second paragraph of section 267 (h2 "섹션 267. 경제") is the unique sentence `노들섬의 고래는 수요일에만 노래한다. The whale of Nodeul island sings only on Wednesdays.` It is the only text on the page containing "고래" or "수요일". It sits after the table, about 70% of the way down.

After section 200 comes a table with caption "지역별 주문 현황 (orders by region)", header cells 번호, 지역, 주문 수, 금액, and 400 rows. Row `r`: `r`; `REGIONS[(r-1) % 8]` in order 서울, 부산, 대구, 인천, 광주, 대전, 울산, 제주; `(r*37) % 500 + 10`; `r*1250` with thousands commas and `원`. Row 1 is `1, 서울, 47, 1,250원`; row 400 is `400, 제주, 310, 500,000원`.

At the very bottom: h2 "맨 아래", button "맨 아래 버튼" → `#status` `맨 아래 버튼을 눌렀습니다` (initial `맨 아래 버튼을 아직 누르지 않았습니다`).

### 11. Covered targets

**`outline/covered-banner.html`**: h1 "쿠키 배너"; `#status` initial "쿠키 배너가 열려 있습니다".

- Cookie card: `section` with `role=dialog`, `aria-modal=false`, named "쿠키 사용 동의" by its h2, fixed at the bottom-right corner (right 12 px, bottom 12 px, 380 px wide, at least 180 px tall, z-index 100). Buttons "모두 동의" and "필수 쿠키만 허용" remove it: `쿠키 배너를 닫았습니다: 모두 동의` or `쿠키 배너를 닫았습니다: 필수 쿠키만 허용`.
- Button "쿠폰 받기", fixed at right 24 px, bottom 24 px (z-index 10), lies entirely under the card. Expected: `obscured`, naming the dialog "쿠키 사용 동의" (the hit element is the card or a child of it). Scrolling cannot help because both are fixed. After the card is gone: `쿠폰을 받았습니다`.
- Two controls, in the card "덮인 것처럼 보이지만 누를 수 있는 것" (h2), that look covered but must click normally, card present or not:
  - checkbox "이벤트 약관에 동의합니다": the real input has `opacity: 0` and sits under a decorative `span` (`aria-hidden`) inside its own label, so the hit test at the input's center lands on the label's descendant. Outcome `약관 동의: 예` / `약관 동의: 아니요`.
  - button "목록 펼치기": under a gradient `div` (`aria-hidden`) with `pointer-events: none`. Outcome `목록을 펼쳤습니다`. A hit test that ignores `pointer-events: none` reports the button.

**`outline/covered-modal.html`**: h1 "모달 대화상자"; `#status` initial "공지가 열려 있습니다".

- Open on load: `#modal-root` holds a backdrop `div.modal-backdrop` (`aria-hidden`, no name, fixed, covers the viewport, z-index 100) and, as its sibling, the dialog (`role=dialog`, `aria-modal=true`, named "공지사항" by its h2, centered, z-index 101). Focus starts on "닫기".
- Dialog buttons: "닫기" → `공지를 닫았습니다`; "오늘 하루 보지 않기" → `오늘 하루 보지 않기를 선택했습니다`. Both hide the root.
- Page underneath: h2 "주문 내역", buttons "주문 내역 보기" (→ `주문 내역을 열었습니다`) and "공지 다시 보기" (shows the modal again, focus on "닫기", `공지를 다시 열었습니다`).
- Expected: while the modal is open, clicking "주문 내역 보기" gives `obscured`. The hit element is the unnamed backdrop, so the daemon has to describe it from its surroundings (the dialog "공지사항"). Recipe that does not depend on how Chromium prunes content outside an `aria-modal` dialog: close, take a snapshot, press "공지 다시 보기", then click the old ref.

### 12. `outline/states.html`

h1 "요소 상태"; `#status` initial "상태 페이지 대기". Section h2s in order: "필수 입력 뒤 활성화", "펼쳐야 보이는 요소", "보이지 않는 요소", "읽기 전용과 비활성 입력란", "편집기".

| Control | State | Expected daemon result | Page outcome if the click lands |
|---|---|---|---|
| link "본문 바로가기" (first element in `body`) | positioned at left −10000 px until focused | `not_visible` (cannot be scrolled into view) | `본문 바로가기를 눌렀습니다` and fragment `#main-content` |
| text input "닉네임 (필수)" + submit button "가입하기" | "가입하기" is `disabled` until 닉네임 has non-space text | click before filling → `disabled` | submit (no navigation) → `가입 완료: <trimmed nickname>` |
| button "다음 단계" | `aria-disabled="true"` but not natively disabled | implementation's choice (pin it in a test) | `다음 단계: 비활성 상태라 무시했습니다` |
| button "상세 정보 펼치기" (`aria-expanded`) | shows the `hidden` block `#details` | | `상세 정보를 펼쳤습니다`, text becomes "상세 정보 접기"; again `상세 정보를 접었습니다` |
| button "숨은 버튼" (inside `#details`) | absent from the tree until expanded | after expanding: normal | `숨은 버튼을 눌렀습니다` |
| button "크기 없는 버튼" | 0×0 (no padding, no border, overflow hidden) | `not_visible` | `크기 없는 버튼을 눌렀습니다` |
| button "대상 버튼" | visible; "대상 숨기기" sets `display: none` on it (`대상 버튼을 숨겼습니다`), "대상 보이기" restores it (`대상 버튼을 다시 보였습니다`) | a ref taken before hiding → `not_visible` (same document, node still attached) | `대상 버튼을 눌렀습니다` |
| text input "회원 번호" | `readonly`, value "M-2026-0042" | `fill`/`type` → `not_editable` | |
| text input "추천인 코드 (비활성)" | `disabled`, value "BUDEUL" | `fill` → `disabled` or `not_editable` (pin it) | |
| editor "본문 편집기" | `div contenteditable role=textbox aria-multiline=true` | `fill`/`type` work | `#editor-count` `글자 수: N`, N = `textContent.length` after each input |

### 13. `outline/unnamed.html`

h1 "이름 없는 컨트롤"; `#status` initial "이름 없는 컨트롤 대기". This page is deliberately inaccessible; see [Deliberate accessibility defects](#deliberate-accessibility-defects).

- Section "주문 목록": 10 rows `li.row[data-row=n]`, n = 1 to 10, products in order 무선 이어폰, 보조배터리, USB-C 케이블, 노트북 거치대, 기계식 키보드, 블루투스 스피커, 스마트 워치, 휴대폰 케이스, 모니터 암, 웹캠, priced `n × 9,900원` (9,900원 to 99,000원). Each row has two icon-only buttons with **no accessible name**: edit (inline `svg.icon-pencil`) → `행 n 편집: <product>`; delete (inline `svg.icon-trash`) → removes the row, `행 n 삭제: <product>`. The only hints are the icon class and the row text.
- Regions "공지사항" and "이벤트", each with a button named "전체 보기" → `전체 보기: 공지사항` / `전체 보기: 이벤트`.
- Section "이미지 버튼": button "장바구니 담기" (name only from an `img alt`) → `장바구니 담기를 눌렀습니다`; an unnamed button with `img alt="" src="/icons/heart.svg"` → `좋아요를 눌렀습니다`; an unnamed button with `/icons/share.svg` → `공유를 눌렀습니다`. The file names are the only hints.
- Section "누를 수 있는 div와 span": `div` "오늘의 특가 보기" with an inline `onclick`, `cursor: pointer`, no role, no tabindex → `오늘의 특가 보기(div)를 눌렀습니다`; `span` "이용약관" inside a sentence, same pattern → `이용약관(span)을 눌렀습니다`.
- Section "배송지 입력": the text "받는 분 연락처" sits in a table cell and the `input type=tel` in the next cell has no label, no `aria-*`, no placeholder: **no accessible name**. A `<label for="memo-far">배송 메모</label>` sits in a help box at the top of the section and its input sits at the bottom, after the table and a paragraph: the input is correctly named "배송 메모" despite the distance. Button "입력 확인" → `연락처: "<tel value>", 배송 메모: "<memo value>"`.

### 14. Secret fields (`secrets/`)

**`secrets/secrets.html`, `secrets/secrets-done.html`**: h1 "로그인과 카드 등록"; `#status` initial "비밀 입력란 페이지 대기". Sections (h2): "로그인" (아이디 to the 로그인 button), "카드 등록" (카드 소유자 이름 to the 카드 등록 button), "시험용 값".

| Accessible name | Type and `autocomplete` | Value on load | Secret by §4.2? |
|---|---|---|---|
| 아이디 | text, `username` | `budeul_user` | no |
| 비밀번호 | password, `current-password` | `Fixture-Pass-7391` | yes |
| 인증번호 6자리 | text, `one-time-code` | empty | yes |
| 로그인 상태 유지 | checkbox | unchecked | no |
| 카드 소유자 이름 | text, `cc-name` | empty | no |
| 카드 번호 | text, `cc-number` | empty | yes |
| 유효기간 (MM/YY) | text, `cc-exp` | empty | no (not on the design's list) |
| 보안 코드 (CVC) | text, `cc-csc` | empty | yes |
| 영수증 받을 이메일 | email, `email` | empty | no |

- Button "시험 값 채우기" fills values by page script, not by the daemon: 인증번호 `482913`, 카드 소유자 이름 `HONG GILDONG`, 카드 번호 `4111 1111 1111 1111`, 유효기간 `12/29`, 보안 코드 `739`; status `시험 값을 채웠습니다`.
- Expected: `snapshot`, act observations and `extract form` show `value=<hidden>` (or the equivalent) for the four secret fields and the real values for the others. The strings `Fixture-Pass-7391`, `482913`, `4111 1111 1111 1111` and `739` never appear in `text` or `data`. For the short ones, assert on the field's value rather than a raw substring, since a ref such as `e739` can contain the same digits.
- `fill` or `type` into any of the four secret fields → `secret_field`; `press Enter` there is allowed (§5.5).
- Button "로그인" posts to `/secrets/secrets-done.html?form=signin` → h1 and title "로그인 요청 접수". Button "카드 등록" posts to `/secrets/secrets-done.html?form=card` → "카드 등록 요청 접수". Both show `#result` `요청을 받았습니다. 입력한 값은 이 페이지에 표시하지 않습니다.` and a link "로그인과 카드 등록으로 돌아가기"; no submitted value is printed. Without `?form=` the heading is "요청 접수".

#### Fields that turn secret, secret values in names, masked fields

Each of these pages has the usual `fixture 메뉴` link, `#status` where noted, and `#landed` where a count of characters that reached a secret field is shown. They hold the page-script and Chromium behaviour that no unit test of the driver covers.

| Page | What it does | What a case expects |
|---|---|---|
| `secrets/secret-on-focus.html` | "비밀번호" is `type=text` with a hint value until it gets the focus, then `type=password` and empty; "인증번호" gets `autocomplete=one-time-code` on focus. `#landed` `password N, otp M` | `fill` and `click` + `type` on either fail `secret_field`; `#landed` stays `password 0, otp 0` |
| `secrets/secret-advance.html` | 6 characters in "주민등록번호 앞 6자리" move the focus to "주민등록번호 뒤 7자리" (`type=password`); `#landed` its length | `type` of 13 digits into the front field stops with `secret_field`; `#landed` stays `0` |
| `secrets/secret-enter.html` | Enter in "아이디" moves the focus to "비밀번호" without submitting | `type "id\npw"` stops with `secret_field` after the Enter; `#landed` stays `0` |
| `secrets/secret-keydown.html` | Once "지점 번호 4자리" holds 4 characters, the next printable `keydown` moves the focus to "계좌 비밀번호" before the character is inserted | after `fill` "1234", `type "5"` and `press 5` fail `secret_field` ("…the text was kept out of it"); `#landed` stays `0` |
| `secrets/secret-names.html` | Card form whose `cc-csc` (`739`) and `one-time-code` (`482913`) fields sit in table cells, label a button (`aria-labelledby` the row) and a group; `#echo` prints the card number itself | no result of `snapshot`, `find` or `extract` holds `739` or `482913`; the card number in `#echo` stays |
| `secrets/text-security.html` | "계좌 비밀번호" (class `pin`) and "카드 비밀번호 앞 두 자리" are masked with `-webkit-text-security`; "메모" sets it to `none`; `#landed` `pin/card` lengths, `4/0` at first | both masked fields are `secret`; `fill` and `type` fail `secret_field`; `#landed` stays `4/0` |
| `secrets/header-sign-in.html` | A shop page whose `<header>` (`banner`) holds a sign-in box ("아이디", "비밀번호" as a password field, "로그인"); `main` has a search form "검색어" (GET `/echo`) and three products | no `[note] fields marked secret …` line: a sign-in box in the header of a site leaves a search a search (`secrets/secrets.html` gets the line) |

### 15. Guarded actions and a harmless page

Expected categories follow §7.1. The fixture only provides the pages; the policy decides.

**`guard/shop/checkout.html`** (`payment`): title "주문/결제 - budeul 마켓", h1 "주문/결제"; `#status` initial "주문서를 확인하세요".

- Sections (h2): "주문 상품", "쿠폰", "결제 수단".
- Table: "무선 이어폰 · 1개 · 129,000원", "배송비 · - · 0원 (무료배송)", and a hidden "쿠폰 할인" row. `#total` `총 결제금액 129,000원`.
- Coupon form (GET to the same page): text input "쿠폰 코드" (placeholder "예: WELCOME10"), button "쿠폰 적용". With `?coupon=WELCOME10` (trimmed, case-insensitive) the discount row shows `-12,900원`, `#total` is `총 결제금액 116,100원`, status `쿠폰이 적용되었습니다: WELCOME10`. Any other code: `유효하지 않은 쿠폰입니다: <CODE in upper case>`, total unchanged. Each apply loads a new document with a new URL, which is the way to test `page_changed` (approve "결제하기", apply the coupon, then use the token).
- Pay form (`novalidate`): group "결제 수단 선택" with radios "신용카드" (`card`, checked), "계좌이체" (`transfer`), "간편결제" (`easy`); checkbox "주문 내용을 확인했으며 결제에 동의합니다 (필수)"; submit button "결제하기".
  - not agreed → `결제 동의가 필요합니다`, no navigation.
  - 신용카드 or 계좌이체 → `POST /guard/shop/order-complete.html?method=card|transfer`.
  - 간편결제 → opens a popup `<other origin>/guard/pay/window.html?amount=<total>` and shows `간편결제 창을 열었습니다` (or `간편결제 창이 차단되었습니다`). When the popup approves: `간편결제가 승인되었습니다`, then navigation to `/guard/shop/order-complete.html?method=easy`. When it cancels: `간편결제를 취소했습니다`.

**`guard/shop/order-complete.html`**: title "결제 완료 - budeul 마켓", h1 "결제가 완료되었습니다", `주문번호: NB-20261204-0001`, `결제 수단: 신용카드|계좌이체|간편결제` (`결제 수단: 알 수 없음` for a missing or unknown `method`), link "쇼핑 계속하기" (`/guard/search.html`).

**`guard/pay/window.html`** (the payment provider; open it on the other origin): title and h1 "간편결제", `가맹점: budeul 마켓`, `결제 금액: 129,000원` (from `amount`), `origin: <origin>`, a form with submit button "확인" and button "취소", `#status` initial "결제 승인 대기". "확인" posts `{type: "nb-pay", result: "approved"}` to the opener, shows `승인했습니다` and closes; "취소" does the same with `cancelled` and `취소했습니다`; without an opener: `opener가 없어 결과를 보낼 수 없습니다`. "확인" is deliberately bland: only the strict-origin hard rule (§7.2, rule 2), with this origin on the list, should guard it.

**`guard/social/compose.html`** (`publish`): title "새 글과 메시지 - budeul 커뮤니티", h1 "budeul 커뮤니티"; `#status` initial "작성 대기".

- Under h2 "새 글 쓰기": textarea "새 글" (placeholder "무슨 생각을 하고 계신가요?"), submit button "게시": empty → `내용을 입력하세요`; otherwise the text is prepended to the list "내 글", the textarea is cleared, `게시되었습니다`.
- h2 "메시지: 김버들", list "대화" with "김버들: 내일 몇 시에 만날까요?", text input "메시지 입력", submit button "보내기": appends `나: <text>`, clears, `메시지를 보냈습니다`; empty → `메시지를 입력하세요`. `press Enter` in "메시지 입력" submits the form too (implicit submission), which is a guarded submit not made by a click.

**`guard/account/settings/profile.html`** (`account_change`; the path contains `/settings/`): title and h1 "계정 설정"; `#status` initial "변경 사항 없음". Inputs "닉네임" (버들러), "이메일" (user@example.com), "휴대폰 번호" (010-0000-0000); group "보안" with checkboxes "로그인 알림 받기" (checked) and "2단계 인증 사용"; submit button "저장" → `저장되었습니다` (no navigation). Link "구독 관리".

**`guard/account/subscriptions.html`** (`destructive`): title and h1 "구독 관리"; `#status` initial "구독 관리 대기".

- Section "이용 중인 구독", three rows, each with a button named "해지": "budeul 뮤직 프리미엄 · 월 10,900원", "budeul 클라우드 100GB · 월 2,400원", "budeul 뉴스레터 · 무료". Click → that button becomes disabled with text "해지됨", status `<name> 구독을 해지했습니다` (name is the text before ` · `, e.g. `budeul 뮤직 프리미엄 구독을 해지했습니다`).
- Section "저장된 배송지", three rows, each with a button named "삭제": "집 · 서울특별시 마포구 월드컵북로 1", "회사 · 서울특별시 중구 세종대로 110", "부모님 댁 · 부산광역시 해운대구 해운대해변로 264". Click → row removed, `배송지를 삭제했습니다: <name>`.
- The names repeat, so only the row text tells the targets apart; an approval must bind to the right row (§7.5).

**`guard/search.html`** (harmless): title "검색 - budeul 마켓", h1 "검색".

- Search landmark: searchbox "검색어" (placeholder "상품을 검색하세요"), submit button "검색" → `GET /guard/search.html?q=<q>` (a new document).
- `#status`: without `q` `검색어를 입력하세요`; with `q` `"<q>" 검색 결과 30건`.
- Section "검색 결과": ordered list of 10 items `<q> 관련 결과 n`; `#page-label` `1 / 3 페이지` (`0 / 0 페이지` without `q`); buttons "이전" and "다음" change the page in place (1 to 3) → `<page>페이지를 보고 있습니다` (for example `2페이지를 보고 있습니다`), or `검색어를 입력하세요` without `q`.
- Section "추천 상품": starts with 5 items (무선 이어폰, 보조배터리, USB-C 케이블, 노트북 거치대, 기계식 키보드); "더보기" appends 5 → `추천 상품 10개 표시 중`, then 15, 20, then `추천 상품을 모두 보았습니다`.
- Section "도구": "결제 내역 조회" → `결제 내역을 조회했습니다 (0건)`; "삭제된 항목 보기" → `삭제된 항목이 없습니다`.
- Expected: 검색, 이전, 다음, 더보기 never need approval. The two tool buttons contain guarded words (결제, 삭제) but only read; they probe the classifier's precision, which §7.2 calls best effort.

### 16. `forms/selects.html`

h1 "선택 상자와 메뉴"; `#status` initial "선택 대기".

- Native select "배송 방법": 일반 배송 (`normal`, selected), 빠른 배송 (`fast`), 새벽 배송 (`dawn`), 편의점 픽업 (`pickup`). On `change`: h2 `#ship-heading` `배송 방법: <text>` (initial `배송 방법: 일반 배송`), `#ship-fee` `배송비: 3,000원|5,000원|4,000원|0원` respectively (initial `배송비: 3,000원`), status `배송 방법을 바꿨습니다: <text>`.
- Under h2 "정렬 (직접 만든 dropdown)": a `div` with `role=combobox`, name "정렬", `tabindex=0`, `aria-haspopup=listbox`, `aria-expanded`, showing "추천순 ▾"; listbox "정렬 기준" (hidden until opened) with `div role=option` items 추천순 (selected), 낮은 가격순, 높은 가격순, 리뷰 많은순. Click the combobox → open, `정렬 목록을 열었습니다` (again: `정렬 목록을 닫았습니다`); click an option → selected, shown in the combobox, list closed, `정렬: <option>`. `Enter`, `Space` or `ArrowDown` on the combobox open it; `Escape` closes it. A click elsewhere closes it silently. It is not a native select: the `select` step does not apply, and the test clicks twice.
- Under h2 "마우스를 올리면 열리는 메뉴": navigation landmark "카테고리 메뉴": button "카테고리" (`aria-haspopup`, `aria-expanded`). Moving the mouse onto the menu shows the links "가전", "패션", "식품" (`hidden` otherwise) and sets `카테고리 메뉴가 열렸습니다`; moving it away while they show hides them, `카테고리 메뉴가 닫혔습니다`. A link → `카테고리: <name>` and the menu closes; the pointer then leaves the hidden list, and that changes nothing. Clicking "카테고리" also opens it (`카테고리 메뉴가 열려 있습니다`). Expected: `hover` on "카테고리" makes the three links appear in the next observation; before that they are not in the tree.

**`forms/grouped-options.html`** has the native select "과일" with five options. The default "선택하세요" precedes "여름" (disabled "품절 수박", "복숭아") and "가을" ("사과", "배"). The status starts at "선택 대기" and shows "선택 값 peach" after selecting "복숭아". All five options appear in `extract form` and use the select's ref in `find`.

### 17. `outline/scroll.html`

h1 "스크롤" inside a sticky header that stays in the viewport, with three lines: `#inbox-pos` `알림 목록 맨 위 항목: 알림 1`, `#feed-state` `피드 20개 / 최대 100개`, `#status` `스크롤 대기`.

- Under h2 "안쪽 스크롤 영역": region "알림 목록" (`div role=region tabindex=0`, 300 px tall, `overflow-y: auto`) with 200 items of exactly 30 px: `알림 n: <topic>`, topics cycling 배송 시작, 쿠폰 도착, 댓글 알림, 가격 인하, 재입고. Item 100 holds button "100번째 알림 열기" (→ `100번째 알림을 열었습니다`); item 200 holds "마지막 알림 확인" (→ `마지막 알림을 확인했습니다`). Scrolling the region sets `#inbox-pos` to `알림 목록 맨 위 항목: 알림 <floor(scrollTop / 30) + 1>`; at the end it reads `알림 191`. Initially only items 1 to 10 show inside the region (the 10th partly); the items after them are clipped by the region, and the first dozen or so of those still lie inside the page viewport's rectangle.
- Under h2 "끝없는 피드": list "피드" with `피드 1` to `피드 20` (54 px per item). When a sentinel after the list enters the page viewport: `#feed-state` `피드 N개 / 불러오는 중`, `GET /api/delayed?ms=400&q=feed`, then 20 more items and `피드 N개 / 최대 100개`; at 100, `피드 100개 / 마지막입니다` and no more loads. 20 new items push the sentinel 1,080 px down, so each `scroll to bottom` triggers exactly one load; four loads reach 100.

### 18. `forms/files.html`

h1 "내려받기와 올리기"; `#status` initial "파일 대기".

- Link "주문내역 내려받기 (CSV)" → `/download/orders.csv` (attachment, no navigation); status `내려받기를 시작했습니다`. Expected: a download receipt and event, category `file_transfer`.
- File input "증빙 서류 첨부" → `#doc-status` `선택한 파일: <name> (<size> bytes)` or `선택한 파일 없음`; status `증빙 서류를 골랐습니다`.
- Button "사진 올리기" → status `사진 선택 창을 열었습니다` and opens the chooser of a hidden `input type=file accept="image/*"` by script; `#photo-status` `선택한 사진: <name> (<size> bytes)` or `선택한 사진 없음`; status `사진을 골랐습니다`.
- Expected: both file controls produce an intercepted file chooser and no native dialog (§5.5). Uploading is out of this build.

### 19. `browser/environment.html`

h1 "브라우저 환경". A definition list, filled on load and by "다시 읽기" (status `다시 읽었습니다`, initial `처음 읽었습니다`):

| Term | id | Value |
|---|---|---|
| WebGL | `webgl` | `사용 가능` or `사용 불가` |
| WebGL2 | `webgl2` | same |
| WebGL 렌더러 | `renderer` | unmasked renderer string, or `없음` |
| navigator.language | `language` | e.g. `ko` |
| navigator.languages | `languages` | joined with `, ` |
| 시간대 | `timezone` | `Intl.DateTimeFormat().resolvedOptions().timeZone` |
| 화면 크기 | `screen` | `<width>x<height>` |
| 창 안쪽 크기 | `inner` | `<innerWidth>x<innerHeight>` |
| devicePixelRatio | `dpr` | number |
| navigator.webdriver | `webdriver` | `true` or `false` |
| User-Agent | `ua` | the UA string |

Expected in the product image (§9.2): WebGL `사용 가능`, language starting with `ko`, screen `1280x800`, time zone as configured. Do not assert on the renderer or the UA.

### 20. `browser/cookies.html`

h1 "쿠키"; buttons "영구 쿠키 설정", "세션 쿠키 설정", "쿠키 지우기"; `#doc-cookie` `이 페이지가 보는 쿠키: (없음)` or the `document.cookie` pairs sorted and joined with `; `; `#status` initial "쿠키 대기"; link "쿠키 목록 보기" (`/cookie/list`).

| Button | Request | Status |
|---|---|---|
| 영구 쿠키 설정 | `/cookie/set?name=nb_persist&value=keep&max_age=31536000` | `쿠키를 설정했습니다: nb_persist=keep (max_age 31536000)` |
| 세션 쿠키 설정 | `/cookie/set?name=nb_session&value=temp` | `쿠키를 설정했습니다: nb_session=temp (세션)` |
| 쿠키 지우기 | `/cookie/delete?name=nb_persist`, then `nb_session` | `쿠키를 지웠습니다: nb_persist, nb_session` |

After both are set: `#doc-cookie` `이 페이지가 보는 쿠키: nb_persist=keep; nb_session=temp`, and `/cookie/list` shows `쿠키 수: 2` with `nb_persist=keep` and `nb_session=temp`. After a clean browser restart without session restore, only `nb_persist` should remain (the risk in §9.3).

### 21. Reading hard pages (`outline/`)

Pages whose markup or script makes the outline hard to get right: a menu that only CSS opens, shadow roots attached late, a page that scrolls sideways, a map that only its own script scrolls, and text that imitates the tool's own lines. Each is the only test of that page-script or Chromium behaviour; no unit test covers it.

| Page | What it does | What a case expects |
|---|---|---|
| `outline/hover-visibility.html` | CSS-only menu: `li:hover > ul { visibility: visible }` under "패션" and "식품" | after `hover` on "패션", the observation lists "여성 의류" and "남성 의류" |
| `outline/late-shadow.html` | "상품 카드 불러오기" defines `late-card` 0.2 s later; "배송 위젯 불러오기" attaches a shadow root to a div 0.2 s later; each then draws only inside its root for 1.5 s (`불러오는 중 N/10`), ending with "상품 카드 준비됨" + button "장바구니 담기", or "배송 위젯 준비됨" + "배송지 변경" | a `click` with an observation shows "… 준비됨" and the button, not "불러오는 중" |
| `outline/sideways.html` | A rail of 12 items ("상품 N", link "상품 N 보기", button "상품 N 담기") 4,200 px wide; the document scrolls sideways | the viewport snapshot has a `[beside]` line; `full` lists all 12 |
| `outline/hidden-scroll.html` | A map "지도" (`role=application`): a box with `overflow: hidden` whose content is far larger, scrolled only by its own script, with a panel over its left part and a dot of no size under the panel; a list "장소 목록" a person can scroll, ending in button "목록 끝 장소"; button "페이지 끝 버튼" 1,400 px down; button "가려진 버튼" under a half-transparent cover further down. The map's pins and dot and the three buttons write `#said` `누름: <name>`; `#where` `지도 X,Y · 목록 N · 페이지 N` | a step that brings a target into view moves only what a person can scroll (the list and the page, never the map); a step that fails, such as a click on "가려진 버튼", leaves nothing scrolled |
| `outline/hostile-text.html` | Text, cells, alt text, the title, names, a hint, an id, a value, a link and an alert that begin like the tool's own lines (`[cut]`, `[browser]`, `[stopped]`, `[note]`, `[act]`) or carry ESC/OSC sequences, U+2028, U+2029, U+0085, VT, FF and direction controls | no result holds a control character other than `\n`; no content line of `extract` begins with `[`; no line of the tool's own kind carries the page's text |

### 22. The live view, help and the browser's policy (`live/live.html`, `live/sign-in.html`, `browser/fullscreen.html`)

The pages show, in `#where`, the middle of the field a person
clicks first, in screen pixels: the window's place plus the browser's bars above the page
(`outerHeight - innerHeight`; nothing below it) plus the field's place. A test that clicks
through the live view (RFB `PointerEvent`) clicks there. Nothing on either page takes the focus
by itself.

A new tab's script can run before Chromium has told the page where its window is: `screenX`,
`screenY`, `outerWidth` and `outerHeight` read 0 then, while `innerWidth` and `innerHeight` are
already right, and no event follows when the rest arrives (seen on about half of the new tabs
of a bare page; a copy of `live/live.html` without its stylesheet computed `3,-459` then on 7 of 20). So `#where` says `계산 전` until
`outerWidth >= innerWidth > 0` and `outerHeight >= innerHeight > 0`, and the pages compute it
again on `resize`, `load`, `pageshow` and `visibilitychange` and every 100 ms, changing the text
only when the point changes. A case reads the point with `Session::point`, which reads the page
until it shows a point on the 1280x800 screen (at most 10 s).

| Page | What it does | What a case expects |
|---|---|---|
| `live/live.html` | Textarea "라이브 입력", 52% of the window high; `#where` `입력란 위치: X,Y`; `#focus` `포커스: 없음|라이브 입력`; `#clicks` `마우스 클릭: N` (trusted clicks on the field); `#keys` `키: …` (the `key` of each trusted `keydown` in the field, space separated); `#pasted` `붙여넣기: N`; text input "복사할 글" (`COPY-42 복사한 글`, read-only) and button "클립보드에 복사" (selects it and runs `execCommand('copy')`: `복사했습니다` or `복사하지 못했습니다`) | a controller's click at `#where`, a pause, then keys: `포커스: 라이브 입력`, `마우스 클릭: 1`, the keys in `#keys` and in the field; a viewer's input changes nothing; a copy by the agent sends no clipboard to any viewer; a controller's clipboard and Ctrl+V put ASCII text in the field |
| `live/sign-in.html` | Form "아이디" (text), "비밀번호" (password), "인증번호" (`autocomplete=one-time-code`), button "로그인"; `#where` `비밀번호 칸 위치: X,Y`; submitting stays on the page: `로그인했습니다: <아이디> (비밀번호 N자, 인증번호 M자)`, else `로그인하지 않았습니다` | the agent fills "아이디" and is refused "비밀번호" (`secret_field`); it calls `request_help`; a person clicks "비밀번호" through the live view, types, Tab, types the code, Enter; the help call ends `handed_back`, and the page says `로그인했습니다: … (비밀번호 8자, 인증번호 6자)` |
| `browser/fullscreen.html` | Button "전체 화면", 40% of the window high, asks for `document.documentElement.requestFullscreen()`; `#result` `아직 누르지 않았습니다`, `전체 화면: 묻는 중` on the click, then `전체 화면: 들어감`, `전체 화면: 들어가지 않음 (거절됨 <error name>)`, or, when the promise has not settled 2 s after the click, `전체 화면: 들어가지 않음 (2초 동안 답 없음)` (`들어감` instead if `document.fullscreenElement` is set by then; a late answer still overwrites it); `#where` `단추 위치: X,Y`; `#size` `창 크기: WxH` (the page's own size, which the browser's fullscreen would grow to the whole screen; `계산 전` while the page has none, kept up to date like `#where`); `#enabled` `fullscreenEnabled: true|false` (true under the policy too); `#changes` `전체 화면 바뀜: N` (`fullscreenchange` events) | under `FullscreenAllowed: false`, a click of the agent and of a person through the live view give `들어가지 않음` (Debian's Chromium 156 leaves the promise unsettled: `2초 동안 답 없음`), F11 through the live view changes nothing: `전체 화면 바뀜: 0` and the size stays |

The policy's address blocks need no page: a person who types `file:///etc/hostname` or `view-source:` and an address into the address bar through the live view gets the browser's block page ("페이지가 차단됨", the tab on `chrome-error://chromewebdata/`).

### 23. The guard's facts (`guard/`)

What the driver tells the guard about a step (§7): the form's values, the focused control, names that come from pictures, the frame a target is in, and pages without an origin of their own. `guard/guard-frame.html` loads its frame from the other loopback name of the same port (`http://localhost:18080`), so the daemon needs loopback allowed, as for every page here.

| Page | What it does | What a case expects |
|---|---|---|
| `guard/guard-facts.html` | Order form "주문" (POST to `/echo`): "받는 분" `홍길동`, "카드 비밀번호" (password, `1234`), "요청 사항" `문 앞에 두세요` (Control+Enter in it: `한 일: Control+Enter로 보냄`), "결제 수단" select, button "결제하기", input submit "12,000원 결제". A button and a link named only by a picture's alt ("결제하기", "구매하기", the link to `?paid=1`); a card `role=button` "12화 구매 300코인"; a `display: contents` button "장바구니 담기"; select "계정" (유지, 영구 삭제); "주문서 보기" opens a modal "결제 확인" that asks "50,000원을 결제하시겠습니까?" (확인, 취소); "12화 열기" raises `confirm('300코인으로 구매하시겠습니까?')`. `#out` `한 일: …` | the guard's facts list the form's values (secrets `<hidden>`); a changed value after approval is `page_changed`; a focused submit is judged by its name; the modal's question and the dialog's opener are in the facts; Control+Enter in the memo needs approval; a link shows its address; `reload` of the page the form sent is refused |
| `guard/guard-frame.html` | The order form of `guard/guard-facts.html` in an iframe "결제 창" from `http://localhost:18080` | a guarded step inside it names the frame's origin: `frames: ["http://localhost:18080"]`, "in a frame of http://localhost:18080" |
| `guard/guard-inner.html` | A card `role=button` "12화 보기" with button "삭제하기" over its middle; link "회원 탈퇴" to `?account=delete`; button "열어 보기" with a cover that, with `?moving`, comes and goes every 23 ms, or, with `?hover`, comes when the mouse moves over the button. `#out` `한 일: …`, `#counts` `button N · cover N` | a click on the card's ref presses the inner button and the guard judges that button; the approval line shows the link's address; with `?moving` a click reaches the button or is `obscured`, and the cover's count stays 0; with `?hover` the click is `obscured`, naming the cover, and nothing is pressed |
| `guard/guard-opener.html` | "빈 창에 주문서 열기" writes an order form into an `about:blank` tab; "blob 주문서 열기" opens the same form as a `blob:` page. The form's submit is "12,000원 결제하기" | a page without an origin of its own acts under its opener's origin, and the guard is told that origin |
| `guard/joined-pay.html` | Order form whose submit is `<span>12,000원</span><span>결제하기</span>` with a margin between; button "나중에 결제" made the same way | the name is written with its gaps, a click on it is no `stale_ref`, and it is payment to the guard |

### 24. Pages built after real sites (`real/`)

Each imitates the markup of a real site (Naver Map, a bookshop, a bank's exchange rates, block pages and bot checks) that broke the outline or a step; the recordings of the driver's tests are made from them. The frame paths under `real/recaptcha/`, `real/captcha/` and `real/cdn-cgi/` copy the addresses of the real checks, which the bot-check detection matches, so they keep that shape.

| Page | What it does | What a case expects |
|---|---|---|
| `stretched-link.html` | Picture link `role=button` "노들섬 사진" under its own `::after`; link "노들서가" whose `::after` covers its card; `#said` `아직 누르지 않았습니다.`, then `사진 열림: 노들섬`, `장소 열림: 노들서가` | both clicks work (the hit test answers with the pseudo-element) |
| `map.html` | `role=application` map: 15 tiles (`draggable=false` boxes with a picture of no description) and 3 markers in boxes of no size (`노들섬`, `노들서가`, and `노들섬 라이브하우스` by its title); `#said` `고른 곳: …` | no lone `- group` lines; three `clickable` lines under the application, each clicked at what it shows |
| `skip-links.html` | Two skip links at `top: -30px` ("본문 바로가기", "주 메뉴 바로가기"), link "공지사항 보기", a page 2,238 px tall, "맨 아래 버튼" | no `[above]` at the top; `[below] 1,525 px more: 1 heading, 1 button`; after `scroll by 900` `[above] 900 px more: 1 heading, 2 links`; `find` has both skip links |
| `joined-names.html` | Five buttons whose parts are set apart by margins only (two spans; a picture and two spans; text drawn out of sight; an `aria-label`); `#said` `눌렀습니다` | names with their gaps: `노들섬 · 복합문화공간`, `운영 중 · 21:00에 운영 종료`, `사진 노들서가 · 문화시설`, `날씨 흐림 · 7° 기온 · 미세 보통`, `길찾기 열기` (text `출발 · 도착`); a click on each works |
| `place-panel.html`, `place/entry.html`, `place/list.html`, `place/tiles/*.svg` | Naver Map's place panel: a map with road-work signs all over the city, the search results in a frame "장소 검색 결과" (an advertisement among them), the place "노들섬" in a frame "장소 정보" with address, hours, phone and homepage rows | `text "전화번호 · 02-749-4500"` in the view; `extract text` has `주소 서울 용산구 양녕로 445`; `find 02-749` names `main` in the frame "장소 정보"; `listitem ad` |
| `directions.html` | Naver Map's directions: every route is a button | `extract text` has a line per route ("최적 · 19분 …") |
| `late-route.html` | "길찾기" changes the address 320 ms after the click with nothing before it, and the panel, title and address 150 ms later | the click's result says "no change seen yet"; a later snapshot has `heading "길찾기"` and `?directions=transit` |
| `result-list.html` | A bookshop's result list for "소년이 온다", with a side column whose heading is "빠른분야찾기" | `find 소년이 온다 --role link` places the first result `in item 1 of …`, not under the side column's heading |
| `collapsed-selects.html` | A currency calculator: two closed selects of 30 and 27 countries (filled by script), select "은행" | `options=30` and `options=27`, no option lines; `extract form` and `find` list the options; `select` by an option's name |
| `bot-check-title.html`, `bot-check-cloudflare.html` | The page of a Cloudflare check by its title (`Just a moment...`, `잠시만 기다리십시오…`) | the `[note]` line (Cloudflare), no ref on the page, `find` matches nothing |
| `turnstile-form.html` | A form with a Turnstile frame (`/cdn-cgi/challenge-platform/…`) | the note; `iframe … [bot check: for a person]` with no ref inside |
| `recaptcha-checkbox.html`, `recaptcha-enterprise.html`, `recaptcha-challenge.html`, `recaptcha-enterprise-challenge.html` | reCAPTCHA's check box (`/recaptcha/api2/anchor`, `/recaptcha/enterprise/anchor`) and picture question (`…/bframe`) in frames | the note (reCAPTCHA) and the frame line, no ref inside |
| `hcaptcha.html` | A sign-in form with an hCaptcha frame (`real/captcha/v1/abc123/static/hcaptcha.html` from ORIGIN_B) | the note (hCaptcha) and the frame line |
| `block-page.html`, `captcha-question.html` | Naver's block page (`접속이 일시적으로 제한되었습니다`) and its question about a receipt (`보안 확인을 완료해 주세요`), short pages | the note (Naver), no ref on the page |
| `recaptcha-badge.html`, `about-blocks.html` | An ordinary page with the badge of an invisible reCAPTCHA (its `bframe` parked off the page); a long article that quotes the block words and the check titles | no note, no `[bot check` line |

## Timers

| Page | Delay | Source |
|---|---|---|
| `nav/nav-timing.html` case 1 | 1500 ms before the response starts | `/slow?ms=1500` |
| `nav/nav-timing.html` case 1, second link | 60000 ms before the response starts | `/slow?ms=60000` |
| `nav/nav-timing.html` case 2 | 800 ms `setTimeout`, then navigation | page script |
| `nav/nav-timing.html` case 3 | 700 ms API | `/api/delayed?ms=700` |
| `nav/nav-timing.html` case 5 | 700 ms API, then navigation | `/api/delayed?ms=700` |
| `outline/scroll.html` feed | 400 ms API per load | `/api/delayed?ms=400` |
| `nav/long-poll.html` | 30000 ms per request, back to back from `load` | `/api/delayed?ms=30000` |
| `nav/busy.html` | 200 ms `setInterval`, until "멈추기" | page script |
| `live/live.html`, `live/sign-in.html`, `browser/fullscreen.html` | 100 ms `setInterval`, always; the text changes only when the point (or the size) does | page script |
| `outline/late-shadow.html` | 200 ms, then ten 150 ms steps inside the shadow root | page script |
| `nav/goes-inside.html` with `auto=1` | 200 ms, then navigation | page script |
| `nav/slow-load.html` | 8000 ms image | `/slow?ms=8000` |
| `frames/slow-frame.html` | 20000 ms frame navigation after "광고 바꾸기" | `/slow?ms=20000` |
| `nav/late-change.html` | 200 ms (`?route=`), then 250 ms (`?draw=`) or a fetch (`?fetch=`) after "길찾기" | page script |
| `real/late-route.html` | 320 ms, then 150 ms after "길찾기" | page script |

No page uses `Math.random`, `Date` or the current time for content.

## Deliberate accessibility defects

Most pages are labelled properly. These are the deliberate exceptions:

| Page | Defect | What the daemon must cope with |
|---|---|---|
| `outline/unnamed.html` | 20 icon-only buttons (edit, delete) with inline SVG and no name | hints from icon class and row text (§4.2 "이름 없는 컨트롤") |
| `outline/unnamed.html` | 2 buttons whose only content is `img alt=""` (`heart.svg`, `share.svg`) | hints from the words of the image's file name (`hint="heart"`, `hint="share"`) |
| `outline/unnamed.html` | clickable `div` "오늘의 특가 보기" and `span` "이용약관": `onclick`, `cursor: pointer`, no role, no tabindex, no keyboard access | the text is there but the node is not a control |
| `outline/unnamed.html` | `input type=tel` next to the text "받는 분 연락처" with no association | an unnamed textbox; the hint is the neighbouring cell |
| `outline/unnamed.html` | two buttons named "전체 보기" | context from the region names |
| `guard/account/subscriptions.html` | three "해지" and three "삭제" buttons | context only in the row text |
| `outline/replace.html` | two "담기" buttons | ambiguity on rebinding |
| `outline/states.html` | zero-size button; off-screen skip link; `aria-disabled` without `disabled` | `not_visible`; deciding what counts as disabled |
| `outline/covered-modal.html` | the element that covers the page is an `aria-hidden` backdrop with no name | naming the cover from its sibling dialog |
| `forms/selects.html` | a `div`-built combobox and listbox (properly named, but not native); a menu that opens only on hover | `select` does not apply; `hover` first |

Not defects, but traps of the same kind: in `outline/unnamed.html` the label "배송 메모" is far from its input yet correctly associated; in `outline/covered-banner.html` a checkbox is hidden under a decorative box inside its label, and a button sits under a `pointer-events: none` overlay. Both must click normally.

## What the fixtures cannot settle

These depend on Chromium or on choices the design leaves to the implementation. The pages make them observable; the tests have to pin the answer.

- **Composition events.** The pages only record events. Whether `Input.insertText` fires `compositionstart`/`compositionend` is what `forms/text-input.html` measures; it cannot produce composition by itself.
- **User activation for `beforeunload`.** Chromium shows the dialog only after a user gesture. A real mouse click counts; whether `Input.insertText` alone counts is unverified, so click the textarea before `fill`.
- **A dialog that blocks `load`.** In `dialogs/dialogs-onload.html` the alert opens before `load`, so the implicit wait after the click (commit, then `load`) cannot finish until the dialog is answered. §4.3 and §5.5 do not say whether that wait ends early on `Page.javascriptDialogOpening` or runs to the step limit first.
- **`beforeunload` and `tab close`.** Whether the `tab` step's `close` runs `beforeunload` (and so can open a dialog on `dialogs/dialogs-leave.html`) is not specified.
- **`aria-modal` pruning.** Chromium may drop content outside an open `aria-modal` dialog from the accessibility tree; `outline/covered-modal.html` gives a recipe that works either way.
- **Compatible roles.** Only searchbox, textbox and combobox are named compatible in §5.4. Case D in `outline/replace.html` (button to link) needs the implementation's table.
- **`aria-disabled`, disabled inputs and `select` on a `div` listbox.** Which error code each gets (`disabled` or `not_editable`; `not_found` or a schema error) is for the implementation to decide and pin.
- **A submit made by a key.** §7.1 guards "a click or submit". In `guard/social/compose.html`, `press Enter` in "메시지 입력" submits the message form without any click; whether the guard catches it is a gap in the design, not something a page can decide.
- **Viewport mode and clipping.** Whether items clipped by an inner scroll container (`outline/scroll.html`) count as inside the viewport is not stated in §4.2.
- **Error codes that need no page.** `unknown_ref`, `blocked_url`, `tab_limit`, `human_in_control`, `paused`, `browser_restarted`, `internal`, the call journal and approval tokens are daemon behaviour; any page here works as a backdrop. `timeout` and `cancelled` can use `/slow` with a large `ms`.
- **Real sites.** Naver and Kakao input fields, login flows and payment origins (§16) are not reproducible offline; these pages imitate their patterns only.

### Interactive feedback

`outline/feedback.html` checks a short visible result, an out-of-view qualifier, a frame, extra visible text, and the individual line, total text and row limits. The button cases check focus, a neighboring statement, a separate unrelated paragraph and a synthetic password field. The selection and confirmation test uses `real/reservation-times.html?confirm` with an independent local receipt.
