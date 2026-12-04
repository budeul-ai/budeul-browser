# R2 fix round: the live view (owner L)

L, 2026-12-04, finished 12:40 KST. Scope: `r2-findings-live.md` 1-12, wiring findings 4 and 7,
and the two additions of 11:55 (lookup by id, Korean paste). Build dir `target/r2-live`.
Files changed: `crates/nb-live/**` (lib.rs, http.rs, relay.rs, filter.rs, token.rs, viewer.rs,
new sha256.rs, viewer/viewer.js, tests/router.rs, examples/serve.rs, examples/probe.rs),
nb-daemon `http/access.rs`, `http/serve.rs` (tests only), `http/people.rs` (tests only),
`image/chromium-policy.json`. Not changed: `display.rs`, `gate.rs`.

## For D first (read before touching control.rs)

1. **`DELETE /v1/live-tokens/{id}`** is yours to route; the store side is done.
   `LiveTokens::revoke(id) -> bool` refuses the token everywhere at once and closes each of
   its connections with 1008 "the live token was revoked". Suggested route (control scope):

   ```rust
   .route("/v1/live-tokens/{id}", delete(revoke_live_token))

   async fn revoke_live_token(State(app): State<AppState>, Path(id): Path<u64>) -> Response {
       if app.live.tokens().revoke(LiveTokenId(id)) {
           StatusCode::NO_CONTENT.into_response()
       } else {
           refused(ApiError::new(ErrorCode::NotFound, "no live token with that id is held"))
       }
   }
   ```

   If the revoked token holds control, hand the browser back in the same call (its input
   stops anyway, since its connections close, but the state would stay HUMAN until idle).
   `access.rs` already lets only the control scope reach `/v1/live-tokens`; the DELETE needs
   no change there (checked: the path is not a person path).
2. **Take naming an id:** `LiveTokens::info(id) -> Option<TokenInfo>` gives the facts of a
   token that may take now: `None` for an id never issued, expired, revoked or forgotten.
   Answer 400 on `None`. Suggest also 400 when `info.role` is `Viewer` (the R2 live review saw
   a viewer's page say "You hold control" after such a take; its input is dropped anyway).
3. **`busy` error code:** the agent's limit on TCP answers 503 with `Retry-After: 1` and, for
   now, code `internal`, whose `next_step` text ("Something failed inside the browser
   service...") is wrong for it. When `ErrorCode::Busy` exists (G's throttle ruling uses
   `busy`), `access.rs::busy()` should use it: one line in my file, whoever adds the code
   may make it.
4. **InputGate** is unchanged. nb-live now also calls `may_send` to decide whether a
   controller's connection outlives its token's expiry (`http.rs::holds_control`, checked
   every 1 s), and `opened`/`closed` still fire once per token (first and last connection).
5. **An expired holder whose last connection closed** cannot hand back with its link (401:
   release takes an expired token only while one of its connections is open). The browser
   then stays HUMAN until `NODEUL_BROWSER_CONTROL_IDLE` (600 s) or a control-scope release.
   Seen on the built daemon (below). Option for D: in `gate.rs::closed`, hand back when the
   token is past expiry and holds control. Not done: the ruling says "then at release or
   idle".
6. **Finding 9 (input overlap)** stays with you, with control finding 3. On my side the relay
   now re-checks the gate every 100 ms after input has passed and lets go (key-ups, empty
   clipboard) without waiting for the viewer's next message; input already written to
   `vnc.sock` (up to one WebSocket message) still lands after a release.
7. `http/people.rs` (my file) had a help test that your RETRY_GRACE change broke (a hang-up no
   longer withdraws at once). I changed it to your rule: after the hang-up the request stands
   and a retry under the id joins it and gets `nobody_came` at the 5 s timeout.

## Findings, one line each

| # | done | how proved |
|---|---|---|
| 1 fullscreen | yes: policy `FullscreenAllowed: false` | Container, CDP eval with a user gesture: under the policy `requestFullscreen()` is refused (TypeError), `fullscreenElement` null, `innerHeight` 713 -> 713; stock policy: granted, 713 -> 800. Keyboard lock: granted under both, but Chromium applies it only in fullscreen, so it is inert now. Pointer lock: refused under both through CDP, inconclusive (no policy for either in Chromium 156: "unknown policy" in its log). The origin in the viewer header was not done (not ruled). |
| 2 file, DevTools, extensions | yes: `URLBlocklist` file, view-source, devtools, chrome, chrome-untrusted; `URLAllowlist` four chrome:// pages; `ExtensionInstallBlocklist: ["*"]` | Container, as the person through the relay (probe keys): Ctrl+T `file:///etc/hostname` shows "페이지가 차단됨" (stock: the file); F12, Ctrl+Shift+I, Ctrl+Shift+J open no DevTools target (stock: `devtools://`); Ctrl+U blocked. chrome://settings, inspect, extensions, flags, downloads, version blocked (stock: open). chrome://policy, sandbox, newtab open. `DeveloperToolsAvailability: 2` was tried and dropped: the driver could no longer open or attach tabs ("no tab is open", "the new tab was not ready within 10 s"); `devtools://*` in the blocklist stops DevTools instead. A separate uid for Chromium: open item. |
| 3 token in the query | yes: `Sec-WebSocket-Protocol: binary, live-token.<hex>`; the server answers `binary`; the query form is gone | Router test `the_socket_takes_a_fresh_live_token_as_a_subprotocol_or_a_bearer_token` (query -> 401, token protocol without `binary` -> 400, answered protocol is `binary` only, no response header holds the token); fails when the protocol is ignored. Container: the built-in viewer (noVNC 1.7.0) in Chromium says "Connected", fragment cleared. |
| 4 input per connection | yes: one connection per controller token, so the token's only connection is the one that sends | Router `each_token_has_its_own_cap_and_the_gate_hears_of_it_once`; fails with `per_controller: 2`. Container: second controller connection 409; a viewer token with the viewer page open: second probe connection 409. |
| 5 expiry, revocation | yes in nb-live; the DELETE route is D's (item 1) | Router `connections_end_at_expiry_unless_they_hold_control` and `a_revoked_token_s_connections_close_and_it_opens_nothing_more`, token unit tests, people test `an_expired_controller_link_hands_back_but_does_not_take`. Each fails when: the expiry timer is removed; the holder is not kept; revoke does not signal; take uses the connected lookup. Container, built daemon: viewer token ttl 3 s, its connection closed after 2913 ms with 1008 "the live token expired" (n=1); a controller holding past expiry stayed open (6 s), take with it 401; an expired token with nothing open 401 on take. |
| 6 all slots | yes: caps per token (controller 1, viewer 2); viewers get 7 of the 8 places, one stays for a controller; a refused try takes no place | Router `viewers_cannot_take_every_place_from_a_controller`; fails when viewers may take all 8. |
| 7 clipboard after hand-back | yes: when input stops passing on a connection that sent input (hand-back, idle, another's take, the connection's end), the filter sends key-ups and one empty `ClientCutText` | Unit `the_clipboard_is_emptied_once_after_input_stops_passing`, relay `when_input_stops_passing_the_relay_lets_go_without_waiting_for_the_viewer`; both fail without it. Container (serve example on the stock image, and the built daemon): the person pastes "clip-wipe-check-N", keeps the connection open, hands back; the agent's `act press Control+V` gets "" ; a build without the empty cut text gives the agent "clip-wipe-check-2". Text the person copied inside Chromium (Ctrl+A, Ctrl+C): `navigator.clipboard` read "copied-by-person" while they held, "" after hand-back. |
| 8 compression | partly: quality 0-8 and compression 0-6 allowed, higher ones dropped from SetEncodings | Unit `set_encodings_keeps_only_the_allowed_ones_in_the_viewers_order`; fails with 9 allowed for either. The throttle on non-incremental requests was not done (not ruled). Not measured (no load tests). |
| 9 input overlap | D's (with control finding 3); my part is the 100 ms re-check | see "For D" 6 |
| 10 clear text | no: deployment note for M4 (ruling) | - |
| 11 noVNC hashes | yes: a unit test hashes every embedded noVNC file against `vendor/novnc.sha256`; SHA-256 written by hand (`sha256.rs`, FIPS 180-4), no new dependency | `the_vendored_files_match_their_recorded_hashes` fails when a recorded hash changes; `sha256.rs` tested on the standard vectors and the 55/56/64/119-byte and 1M-byte cases. |
| 12 caching | yes: each static file has an ETag (first 32 hex digits of its SHA-256), `Cache-Control: no-cache` stays, `If-None-Match` answers 304 | Unit `if_none_match_names_the_tag_or_everything`, router page test (ETag, 304); fail when the tag never matches. Bytes saved not measured in a browser. |
| wiring 4 agent on TCP | yes: at most 16 agent calls in flight on TCP; the 17th gets 503 at once with `Retry-After: 1`; control, live and health keep their room under the 64-connection cap | Access `on_tcp_the_agent_has_a_limit_of_its_own_and_the_others_room`, serve `agent_calls_cannot_take_every_connection_from_a_probe`; both fail when the agent is not counted. Container, built daemon: 16 `act wait 6000` over TCP, then a 17th call refused at once with the message; `/healthz` and the control scope's `/v1/state` 200 meanwhile; the 16 finished ok. |
| wiring 7 expired take | yes (same as 5) | as 5 |
| 11:55 lookup by id | yes: `LiveTokens::info(id)` | Unit `a_token_is_looked_up_by_id_while_it_may_take`. The 400 is D's. |
| 11:55 Korean paste | yes, one way: the viewer may use the extended clipboard towards the browser (UTF-8 text); nothing comes back | See next section. |

## Korean paste (11:55 addition)

The filter stayed small (`is_clipboard_caps` and a fixed 16-byte message, about 35 lines):

- The viewer's capabilities message is replaced by fixed ones: caps, request, text. Xvnc
  therefore never sends the viewer a notify or a provide (it sends those only to clients that
  list them), only requests for the text the viewer announced.
- From the viewer, notify (text only, no payload) and provide (text only) count as input:
  they pass only while the gate is open, like keys. Request, peek and any other format close
  the connection with 1008.
- Xvnc's own way out stays off (`-SendCutText=0 -SendPrimary=0 -AllowOverride=` in
  `display.rs`), so no plain ServerCutText either.

Proof:
- Unit tests on the rewrite, on notify and provide as gated input, and on the refusals; they
  fail when the caps pass unchanged or a request is let through.
- Container: the probe sends noVNC's sequence (caps reply, notify, Ctrl+V, provide on
  request) with "붙여넣은 글". The field read "붙여넣은 글" on the serve example, and on
  the built daemon also over a selected text. A plain ClientCutText of the same text gave
  "ë¶ì¬ë£ì ê¸". Xvnc sent only its caps and the request; the `copy` check (select,
  Ctrl+C, wait 5 s) got no ServerCutText.
- On the stock image (built before `-SendCutText=0` was added) a selection reached the
  viewer as a plain ServerCutText: the flags in `display.rs` are what keeps the way out
  shut, not the filter.

The built-in viewer page has no paste control: noVNC sends Ctrl+V as keys, and the text must
come from the page through `rfb.clipboardPasteFrom(text)`. With these capabilities noVNC sends
it as UTF-8. A web client that wants paste calls that.

## What changed on the wire

- `GET /v1/live`: the token goes as the subprotocol `live-token.<64 hex>`, offered beside
  `binary`; the server answers `binary` and never echoes the token. `Authorization: Bearer`
  still works (non-browser clients, e2e). `?token=` is ignored (401). `live-token.*` without
  `binary`: 400 `invalid_argument`.
- Refused opens: 401 (unknown, expired or revoked token), 409 `wrong_state` ("this
  controller link has 1 live connection open already, the most it may have; close it
  first"), 503 `internal` (8 open, or the 7 viewer places used).
- Closes: 1008 "the live token expired", 1008 "the live token was revoked".
- `/v1/live/state` and `POST /v1/control/release`: still answer for an expired token while one
  of its connections is open. `POST /v1/control/take`: a fresh token only.
- Clipboard: extended clipboard viewer -> Xvnc only (above). At hand-back Xvnc gets key-ups
  and an empty ClientCutText.
- SetEncodings: quality pseudo-encodings -32..-24 and compression -256..-250 kept, others
  dropped without an error.
- Static files: `ETag`, 304 on `If-None-Match`.
- Agent scope on TCP: 503, `Retry-After: 1`, code `internal` (to become `busy`).
- Policy: no fullscreen; blocked `file://`, `view-source:`, `devtools://`, `chrome://`,
  `chrome-untrusted://` except chrome://newtab, policy, sandbox and the `top-chrome` WebUI;
  no extension installs.

Who has to follow:
- Built-in viewer: done (`viewer.js` passes `wsProtocols`).
- Web app or any other noVNC client: `wsProtocols: ['binary', 'live-token.' + token]`,
  nothing in the URL; paste through `clipboardPasteFrom`.
- CLI (harness): a `live-token revoke ID` command once D's DELETE route exists.
- e2e (harness part 3), cases that break or should be added:
  - `eight_live_connections_share_the_display_and_a_ninth_is_refused`: one viewer token can
    no longer open 8 (third gets 409). Use 4 viewer tokens at 2 each: 7 open, the next viewer
    try 503, a controller token still gets the eighth place, then 503 for anyone.
  - `live_tokens_expire_and_the_log_keeps_none`: the kept connection now closes at expiry
    (1008 "the live token expired") and take with the expired token is 401. New
    expectations: take before expiry, keep the connection, wait past expiry, it stays open;
    release with the expired token 200; the connection closes within about 1 s with 1008;
    state 401 after.
  - `probes/http.py` "live": still 401 (zero token in the query); any query token is 401 now.
  - `the_clipboard_goes_in_and_never_out` should still pass (the paste lands before the
    release). Worth adding: after the release, an agent's Ctrl+V gets nothing.
  - New: Korean paste over the extended clipboard; 409 for a second controller connection;
    400 for the token protocol without `binary`; revoke closes (after D).
- Docs (not my files): `docs/design.md` lines 659 and 791 still show `/v1/live?token=`, and
  line 672 says open connections outlive expiry. The Containerfile comment on the policy does
  not mention the new keys.

## Decisions

- Viewer places: 7 of 8 (`connections - 1`); one always stays for a controller.
- A refused try takes no place and is not counted against its token (places first, then the
  token's count).
- A controller past expiry that holds control is checked every 1 s; its connection closes
  within about 1 s of the hand-back.
- The gate is re-checked every 100 ms, and only on a connection that has passed input.
- `SetPrimary` stays on (no `-SetPrimary=0`, unlike the finding's suggestion): with it on, the
  empty cut text at hand-back replaces PRIMARY as well, which also drops a selection the
  person made inside Chromium.
- `DeveloperToolsAvailability` is not set (it breaks the driver); `devtools://*` is blocked.
- Allowed chrome:// pages: `newtab` (Ctrl+T), `policy` and `sandbox` (`dev/smoke.sh` reads
  them; neither shows a secret), `top-chrome` (Chromium's own WebUI such as the omnibox popup;
  without it the popup became a blocked "page" target).
- The lookup by id answers only for a token that may take now.
- The agent's TCP limit is 16 calls, refused at once rather than queued.

## Mutation checks (each fix reverted by hand, the named test run, the file restored)

| change | failing test |
|---|---|
| protocol token ignored | `the_socket_takes_a_fresh_live_token_as_a_subprotocol_or_a_bearer_token` |
| `per_controller: 2` | `each_token_has_its_own_cap_and_the_gate_hears_of_it_once` |
| viewers may use all 8 | `viewers_cannot_take_every_place_from_a_controller` |
| no expiry timer | `connections_end_at_expiry_unless_they_hold_control` |
| holder not kept past expiry | same |
| revoke does not signal | `a_revoked_token_s_connections_close_and_it_opens_nothing_more` |
| take accepts expired-but-connected | token `an_expired_token_serves_only_state_and_release_while_connected`; people `an_expired_controller_link_hands_back_but_does_not_take` |
| no empty cut text | `the_clipboard_is_emptied_once_after_input_stops_passing` (+3 filter tests) |
| relay does not re-check the gate | `when_input_stops_passing_the_relay_lets_go_without_waiting_for_the_viewer` |
| relay ignores the outside stop | `the_stop_from_outside_ends_the_connection_and_lets_go` (it hung before; now bounded by a 5 s timeout) |
| viewer caps passed unchanged | `the_viewer_s_clipboard_capabilities_pass_as_fixed_ones_whatever_the_gate` |
| clipboard request accepted | `requests_peeks_and_other_formats_are_refused` |
| quality 9 or compression 7-9 allowed | `set_encodings_keeps_only_the_allowed_ones_in_the_viewers_order` |
| ETag never matches | `if_none_match_names_the_tag_or_everything` |
| a recorded noVNC hash changed | `the_vendored_files_match_their_recorded_hashes` |
| agent on TCP not counted | `on_tcp_the_agent_has_a_limit_of_its_own_and_the_others_room`, `agent_calls_cannot_take_every_connection_from_a_probe` |

## Gates

- `cargo test -p nb-live`: 43 + 10 pass. `cargo test -p nb-daemon`: 103 pass (12:35, tree as it
  was then, others' work included).
- Clippy (nb-live, nb-daemon, all targets): no warning in my files. `-D warnings` cannot run
  to the end: nb-driver, `rules.rs`, `calls.rs`, `control.rs` and `http/tests.rs` have
  warnings (not mine).
- `cargo fmt`: my files clean (others' files have diffs). `cargo deny check`: ok.

## Not verified

- amd64; the image was not rebuilt. Proofs ran on `localhost/nodeul-browser:dev` (built
  2026-12-03 23:05 UTC) with my policy and the serve/probe examples copied in, and on a
  second box with the daemon cross-built from the tree at 12:19 KST (others' work in progress
  included).
- `dev/smoke.sh` and e2e with the new policy.
- Pointer lock (no policy in Chromium 156; the CDP check was inconclusive).
- An extension install from the Web Store: only the policy is loaded (no store access tried).
- noVNC's own `clipboardPasteFrom` in a browser; the probe sends the same messages.
- The DELETE route end to end (D's).
- Cache savings in a real browser; proxies' logs.

## 15:09 addition: Korean typed through the viewer arrived as jamo

Handoff: coordinator-state.md, "15:09 ...", "Handoff to the live fixer". Done in the built-in
viewer, `crates/nb-live` only; nothing changed on the server or the wire format.

**Cause** (consistent with the coordinator's reading). The viewer gave noVNC's canvas the focus.
A canvas is not editable, so the person's input method never composes there. Each key press
arrives with its jamo and goes out as one keysym. The remote Chromium has no input method,
so each keysym became one character. The probe confirms the remote side: one keysym per jamo
arrives as one jamo.

**Change** (`viewer/ime.js` new, `viewer.js`, `index.html`, `viewer.css`, `viewer.rs` serves
the new file):

- Keys now go through a hidden text area (`#ime`) instead of the canvas. noVNC's own
  `Keyboard` class reads its keys, so plain keys, shortcuts, the macOS key mapping and caps
  lock work as before. `rfb.focusOnClick` is off; the field gets the focus when the person
  holds input and on each press on the screen.
- `Composer` (registered before noVNC's handler) keeps the input method's key presses from
  noVNC: keyCode 229 / `Process`, `isComposing`, or any key while a composition runs. It
  types what the composition commits.
  - Text inserted without a composition (`insertText`: phone keyboards, emoji picker,
    dictation) is typed too.
  - A press on the screen first types what is being composed and ends the composition, so the
    click cannot overtake the text.
  - At hand-back the composition is dropped.
  - While composing, the field shows the text (class `composing`) at the last press point,
    where the input method also opens its candidates.
- Typed text becomes keysyms: Latin-1 as itself; line break and tab as Return and Tab;
  everything else as its Unicode keysym (0x01000000 + code point).
- `KeySender` sends all key events in order, at most 16 presses of keysyms outside the key map
  per 150 ms. The reason (measured in Xvnc 1.15 with the image's key map, n=1 each):
  - Xvnc has 19 free key codes for such keysyms and reuses the oldest. The keymap dump shows
    19 added (`T`-named) codes.
  - The remote Chromium reads the key map late, so a burst of more than 19 new characters
    comes out as later ones: 10, 16 and 19 at once arrived right; 24 had 5 wrong, 40 had 21
    wrong, 300 all wrong.
  - With an Xvnc round trip between groups of 10, 60 arrived right.
- The viewer role and a person who does not hold input still send nothing. Keys go through
  `rfb.sendKey`, which noVNC drops while `viewOnly` is set, and the server's gate is
  unchanged.

**Proof:**

- `crates/nb-live/tests/viewer/ime.test.mjs`, 9 tests, run with
  `node --test crates/nb-live/tests/viewer/ime.test.mjs` (Node 22.7 or later, which loads
  `ime.js` as a module). They feed the event sequences Chrome fires:
  - Korean "한글": two syllables, with the macOS double Enter.
  - Japanese "日本" from romaji with conversion; Chinese "中国" from pinyin.
  - Plain keys and Ctrl+C; commit before a click; drop at hand-back.
  - insertText with an emoji; Firefox's late input event.
  - The pacing with a fake clock; the timer called plainly.
  - Each test fails when its part is removed: the key filter, the commit typing, the Unicode
    keysyms, the pacing, the commit before a click.
  - The plain-call test came from the container: the first build called `setTimeout` as a
    method, which Chromium refuses.
  - **Not in any gate yet:** cargo does not run it. The harness or the coordinator should add
    the line above to the gate.
- **Container proof** (`nodeul-browser-live`, image `:dev` = `:m2` 35d5c60d5847, the image's
  daemon and policy, the example server rebuilt with the new viewer, n=1):
  - Setup: the real viewer page runs in a background tab of the box's own Chromium. The field
    page is in front, so what the relay types lands there. The person's input method is
    emulated with CDP `Input.imeSetComposition` and `Input.insertText`, which go through
    Chromium's input-method path into the page and fire real composition events.
  - Composing ㅎ/하/한 then ㄱ/그/글: the remote field read "한글". While composing, the
    viewer's field showed "한" with class `composing`.
  - Enter, "日本" (from に/にほ/にほん) and "中国": the field read "한글\n日本中国".
  - Plain keys a, b: "ab". Ctrl+A then c: "c" (the shortcut selected all).
  - Composing 가, then a click on the screen: "가" arrived, composition ended, focus stayed
    on the field.
  - One commit of 40 new syllables: all 40 right in 0.4 s.
  - Hand-back worked.
  - Viewer role: the same composition and a key sent nothing (relay input count 0, remote
    field empty).

**Japanese and Chinese** use the same path: whatever the input method commits (kana, kanji,
hanzi, after conversion) is typed as Unicode keysyms. The keys of the conversion itself
(Space, Enter, arrows, number keys while choosing a candidate) stay with the person's input
method and are not sent.

**What needs a person typing** (the user's try):

- A real input method in a real browser: macOS Korean 2-set, Japanese and Chinese in Chrome;
  then Safari, Firefox, Windows (MS IME) and Linux (IBus/fcitx).
  - Every sequence above is Chrome's as documented and as the CDP emulation fires it, not as
    recorded from an OS input method.
  - The points most likely to differ: the first key of a syllable must come as keyCode 229
    (if a browser gives the real key code, that jamo goes out as before); the Enter or Space
    that ends a Korean syllable must arrive again after the commit (Chrome on macOS does;
    otherwise the person presses Enter twice).
- Where the candidate window opens (next to the last press on the screen).
- Shortcuts while the Korean input mode is on (for example Ctrl+C typed as Ctrl+ㅊ): this
  path is noVNC's as before; not checked, not changed.
- Dead keys (Option+E, E on macOS) should now arrive as "é" through a composition; not tried.
- On a phone, taking control now focuses a text field, so the on-screen keyboard opens;
  typing goes through `insertText`; not tried.

**Limits:**

- A commit longer than 16 characters outside the key map waits 150 ms per 16. A click made
  during that wait can overtake the rest; clicks do not go through `KeySender`.
- If the remote browser is stalled for longer than it takes to type 19 new characters, the
  earlier ones can still come out wrong. The cause is Xvnc's key code reuse; the pacing only
  covers bursts.
- Other clients (a web app with its own noVNC) need the same handling: Unicode keysyms for
  composed text, and at most 16 new characters per burst.

## 15:29 addition: paste in the built-in viewer

Task (coordinator-state.md, "15:29"): while the person holds input, Cmd+V on a Mac and
Ctrl+V elsewhere paste the person's clipboard text into the remote browser.

**What changed** (all in `crates/nb-live`):

- `viewer/paste.js` (new, served; added to `OWN` in `src/viewer.rs`).
  - `isPasteKey`: Cmd+V on a Mac, Ctrl+V elsewhere. Shift is allowed (paste as plain text);
    Alt, and Ctrl and Cmd together, are not. The key is the layout's V. When the layout gives
    no Latin letter there (Korean, Russian), the key where V is counts.
  - `Paster`. Its keydown listener is added before noVNC's.
    - The paste shortcut is stopped from reaching noVNC (`stopImmediatePropagation`) but not
      prevented, so the person's browser pastes and fires `paste` on the hidden field.
    - The `paste` handler always prevents the default, so nothing goes into the field.
      Without input held it does nothing. Otherwise it reads `clipboardData.getData('text/plain')`
      and does nothing when that is empty.
    - Lone surrogates become U+FFFD (`toWellFormed`), because noVNC's UTF-8 encoder would
      throw on them.
    - It refuses a text whose provided form is too long, with a line in the notice area.
    - It commits a running composition, then `sender.paste(() => rfb.clipboardPasteFrom(text))`.
  - `forgetWhenProvided` wraps `RFB.messages.extendedClipboardProvide`, so the page drops
    noVNC's copy as soon as it has been given to Xvnc.
- `viewer/ime.js`, `KeySender`:
  - It tracks the modifiers it has sent down and not up, by code (Shift, Control, Meta, Alt,
    Super, Hyper, ISO_Level3/5_Shift, Mode_switch).
  - `paste(announce)` queues a step that runs in order with every other key. At its turn it
    calls `announce()`, then sends a plain Ctrl+V:
    - A Control the remote already holds stays down. Otherwise Control_L goes down before the
      V and up after it.
    - Every other held modifier is let go of while Control is down, and pressed again after
      the V. noVNC still holds it in its own list and sends its release later.
  - `clear()` (hand-back) also forgets the held modifiers. Without that, a later paste would
    press a stale modifier again and leave it stuck.
- `viewer/viewer.js`: wires the `Paster` (`holding = typing`, `mac = isMac() || isIOS()` as
  noVNC decides, refusals to `#notice`). `forgetPaste()` sets `rfb._clipboardText = null` once
  the text is provided, at hand-back (`holdKeys(false)`) and at disconnect.
- `tests/viewer/paste.test.mjs` (new, 14 tests). The run line in both test files is now
  `node --test crates/nb-live/tests/viewer/*.test.mjs`; a directory argument does not work.

**`_clipboardText` and the hand-back** (TigerVNC 1.15 source, SConnection.cxx):

- The wipe is a plain empty `ClientCutText`. `clientCutText` sets `hasRemoteClipboard = true`
  and `clientClipboard = ""`.
- From then on `requestClipboard()` answers X reads locally with "". It asks the client again
  only after a new notify, which only a new paste sends, and that paste replaces
  `_clipboardText`. Xvnc never sends peek.
- A provide also sets `hasRemoteClipboard = true` and keeps the text in Xvnc, so later reads
  never come back to the page.
- So after a hand-back and a new take, a request from Xvnc could not have been answered with
  the old text. noVNC itself would keep the text in the page until the next paste or a
  provide from the server, though. The page now drops it once it has been provided, at
  hand-back and at disconnect.

**Decisions:**

- **The size limit.** The relay ends a connection whose `ClientCutText` is longer than 64 KiB.
  The paste is refused when the inflated provide payload (4-byte length, UTF-8 with CRLF line
  breaks, NUL) is more than 64 KiB − 512 = 65024 bytes, that is 65019 bytes of text. Deflate
  adds only a few dozen bytes to data that does not compress, and the test deflates 65024
  random bytes with zlib (`Z_FULL_FLUSH`, as pako) to check the margin. The refusal reads
  "Not pasted: the text is 68.4 KiB; at most 63.5 KiB can be pasted." It stays until the
  next take or hand-back clears `#notice`.
- **Modifiers are pressed again, not swallowed.** The remote ends up holding what the person
  holds. Cmd+V followed by Cmd+A with Cmd still down then goes out as noVNC always sent it,
  not as a bare "a".
- **The other modifiers are let go of while Control is down.** The remote never sees a bare
  Alt tap before the V (noVNC sends Cmd as Alt_L).
- **Only modifiers are let go of.** A letter held down is not pressed again, which would type
  it once more.
- **The `RFB.messages` wrapper.** This is the one hook noVNC has for "the text was given";
  Xvnc answers later reads itself.
- **No `isTrusted` check.** Only the page's own script could fire a synthetic paste.

**Behaviour change to tell people:**

- On Windows and Linux viewers, Ctrl+V now pastes the person's own clipboard. It used to send
  Ctrl+V to the remote, which pasted the remote's clipboard.
- So text copied inside the remote browser (Ctrl+C there) can no longer be pasted with Ctrl+V
  from the viewer. The remote's context menu Paste still pastes it.
- On a Mac, Cmd+V is the new paste. Control+V still goes to the remote as before and pastes
  the remote's clipboard.
- Copy out stays shut as built.
- Xvnc also takes PRIMARY at the notify (SetPrimary is on), so a middle click in the remote
  pastes the same text.

**Proof:**

- **Node** (`node --test crates/nb-live/tests/viewer/*.test.mjs`): 23 of 23 pass (9 input
  method, 14 paste).
  - Mutation run (scratch `r2/mut/mutate-paste.py`, one change at a time on a copy): 23
    mutations, all caught.
  - Paste.js mutations: keydown not stopped; keydown prevented; paste not prevented; no
    holding check; no empty check; no size check; no CRLF in the size; UTF-16 size; no
    commit; no `toWellFormed`; forget only on success; forget before the provide; Alt
    allowed; Ctrl counted as the Mac shortcut; no KeyV fallback.
  - KeySender mutations: announce outside the queue; no release of the other modifiers; no
    second press; Control always pressed; held modifiers kept at `clear()`; held not deleted
    on key up; non-modifiers tracked; release before the Control press.
- **Container** (`nodeul-browser-live`, image `:dev`, examples built from this tree;
  scratch `r2/paste-proof.py`).
  - Setup: the real viewer in a background tab of the box's Chromium (CDP with focus
    emulation, clipboard permission granted to the viewer's origin) and the field page in
    front.
  - The page's own WebSocket sends were recorded: `K±keysym` for a key event, `C` for a
    `ClientCutText`. n=1 per line.

  1. The person's clipboard holds a Korean text with 日本語, 中文, an emoji and Latin-1. A
     real Ctrl+V on the viewer page (Chromium's own paste key on Linux) fired one trusted
     `paste` event.
     - The remote field got the text whole.
     - Sent: `K+ffe3 C notify K+76 K-76 K-ffe3 C provide 100 B`. The person's Ctrl went
       down, then the announce, then V with that Ctrl, and no second V from noVNC.
  2. After it, plain `a b` arrived as "ab", and Ctrl+A then c left "c": no stuck key.
  3. Chromium's own clipboard held "DECOY". A paste event carried 64 random printable
     characters. The field got all 64 and no decoy, so the text came through the relay and
     Xvnc. Sent: `C notify K+ffe3 K+76 K-76 K-ffe3 C provide 81 B`.
  4. The field held "old text, to be replaced". Ctrl+A through the viewer, then Ctrl+V of
     "선택한 글을 바꿈 replaced": the field held only the new text.
  5. After the provide, noVNC's copy was null. A Ctrl+V sent to the field page alone (not
     through the viewer) pasted the text again, and the page sent nothing: Xvnc answered
     from its own copy.
  6. noVNC's copy, set by hand (Chromium reads the clipboard at every Ctrl+V, so a copy that
     was never asked for cannot be made otherwise), was dropped at hand-back.
  7. 70000 characters: the notice read "Not pasted: the text is 68.4 KiB; at most 63.5 KiB
     can be pasted.", nothing was sent and the connection stayed up. An empty paste sent
     nothing.
  8. Mac path, with `navigator.platform` overridden to MacIntel and left modifiers sent with
     location 1, as a keyboard does. Cmd+V (Meta, then V with the paste command) on
     "맥에서 Cmd+V 한글" arrived whole.
     - Sent: `K+ffe9 C notify K+ffe3 K-ffe9 K+76 K-76 K-ffe3 K+ffe9 K-ffe9 C provide 41 B`.
       Cmd went out as Alt_L, was let go of while Control was down, and was pressed again
       for the person's own release.
     - Then "ab" and Ctrl+A c worked. The final Alt_L tap did not move the focus in the
       box's Chromium or openbox.
  9. The largest paste allowed, 65019 random printable characters, arrived whole as a 54009 B
     provide, and the connection stayed up. One character more was refused. (My wire parser
     printed `?` after the provide because noVNC sends a large message in several
     `send` calls.)
  10. Viewer role: a real Ctrl+V and a paste event. The remote field stayed empty, the relay
      passed 0 input messages, the page sent nothing, and noVNC kept no copy.

- **Gates:** `cargo fmt --check`, `cargo test -p nb-live` (43 + 10, including the test that
  every file in `viewer/` is served) and `cargo clippy -p nb-live --all-targets
  --all-features -D warnings` are clean. The box was removed afterwards.

**What could not be proved without a person:**

- A real Cmd+V on a real Mac browser. The box's Chromium is Linux: Ctrl+V there is a real
  key binding, but the Mac's Cmd+V was emulated (platform override plus the paste command
  on the key).
  - Not checked: that Chrome, Safari and Firefox on macOS fire `paste` after a keydown of V
    that was stopped but not prevented, when noVNC prevented the Meta keydown before it.
  - Not checked: that Cmd+V during a macOS Korean composition ends it first.
- The person's own clipboard: the proof wrote the box's clipboard through
  `navigator.clipboard`. Not checked: rich text or images copied from another app (text/plain
  should be read; an image alone should paste nothing), and Windows or Linux browsers.

**What a person should try:**

- On a Mac in Chrome, then Safari and Firefox: take control, click a text field in the
  remote, and press Cmd+V:
  - with Korean text from another app;
  - with a long text (some KiB);
  - over a selection.
- Then type, and press Cmd+A and Ctrl+A, to check that nothing is stuck.
- Cmd+V while composing a Korean syllable.
- Copying an image only, then Cmd+V: nothing should happen.
- After handing back, the agent's paste (`press Control+V`) gets nothing.
- As a viewer: Cmd+V does nothing.

**What README and docs should say** (not mine to edit):

- README §live view, beside the clipboard line (147):
  - 제어를 쥔 동안 Cmd+V(Mac)나 Ctrl+V(그 밖)는 사람의 클립보드 글을 원격 브라우저에 붙여 넣는다.
  - 글만 간다. UTF-8로 63.5 KiB까지이고, 더 길면 거절 문구가 뜬다.
  - Mac의 Control+V는 원격 브라우저 안에서 복사한 것을 붙여 넣는다.
  - Windows와 Linux에서는 원격에서 복사한 것을 원격의 오른쪽 클릭 메뉴로 붙여 넣는다.
- README 233: drop "고치는 중이다" once the jamo fix is accepted (it is).
- design.md 757: replace "붙여넣기 칸은 없다. noVNC는 Ctrl+V를 키로 보내므로 …" with how the
  built-in viewer does it, which is also what a web client should copy:
  - The page leaves the paste shortcut to the browser and takes the text from the `paste`
    event.
  - It calls `rfb.clipboardPasteFrom`, then sends a plain Ctrl+V in order with the keys.
  - It refuses texts over the limit.
  - It drops noVNC's `_clipboardText` once provided and at hand-back.
- design.md 733 and the §16 row 1413 ("진짜 브라우저의 noVNC clipboardPasteFrom으로 …
  미확인"): confirmed in the box's Chromium with the real viewer and a real Ctrl+V (Linux).
  Cmd+V on a real Mac is still unchecked.
