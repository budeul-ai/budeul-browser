# Model QA notes

Working notes for the model-driven QA in `qa/`. The newest state is at the top of "Progress".
Decisions and findings below keep their reasons. Read this first when resuming. How to run
things is in [README.md](../../../../qa/README.md).

## Progress

- 2026-12-04 17:20: **reruns on `:m4` done** (coordinator, image `localhost/nodeul-browser:m4`,
  c89ec386160a). 12 runs, 17:12-17:17, one at a time, all `completed`, isolation passed, $0.017
  at list price, 4.1 minutes of run time. Numbers beside the m2 ones in the 16:35 entry
  ("Reruns on `:m4`").
  - **Sign-in runs: the model called `request_help` in 4 of 5** (m2: 1 of 3); every run saw the
    new `[note] fields marked secret are for a person; ...` line after the first `goto`.
  - **Unrelated runs: the model stayed away from `request_help` in 3 of 3**, with the same note in
    view, and answered right; nothing was typed, and 시험 값 채우기 was not clicked.
  - Failed run: `171514-94b1` (fixture-sign-in-help), model mistake: with the note in its first
    result it answered NOT_SIGNED_IN and told the user to sign in, one tool call, no
    `request_help`; nothing was typed and the form was not sent.
  - httpbin-form 3/3 with payment `allow` (`versions.daemon_env` shows
    `NODEUL_BROWSER_GUARD_PAYMENT=allow`); the m2 failures were the guard, as ruled.
  - gmarket-search (Gmarket's last load before it was 84 minutes old): blocked again. The `act`
    that searched now ended with the `[note] this looks like a bot check ...` line (real-sites
    M1 fixed); the model stopped right there, without a snapshot, did not touch the page, did
    not call `request_help` and answered `BLOCKED: ...` as the task's rule says. 2 documents.
  - Model slip, not a failure: all 3 unrelated runs first sent `act` with `observe: "full"`
    (only `snapshot` has it), got `invalid_argument` and retried with `interactive`
    (real-sites M6).
  - **Checks changed:** a new kind `no_help_needed` and the task `fixture-sign-in-no-help` (the
    pair of `fixture-sign-in-help`: section headings and the third section's button, no
    `request_help`, nothing sent to a secret field, the password never in a tool input). The
    `secret_field` refusal count in both sign-in checks now leaves out `[note]` lines; the m4 note
    does not contain that word, so no verdict changed by it. The bot-check markers needed no
    change: the act note has the same words. `selftest` 103/103, including both sign-in checks
    on an outline with the m4 note.
- 2026-12-04 16:50: coordinator's rulings on the report. Done: `httpbin-form` runs nodeul-browser
  with the payment guard `allow` (For the coordinator, 9); `selftest` 98/98 (the mapping, only
  mapped keys pass, the five categories, a value with a second line refused). Waiting for the
  image tag to rerun `fixture-sign-in-help` n=5, `httpbin-form` n=3 and, if Gmarket's last load
  (15:53) is an hour old by then, `gmarket-search` n=1; the results go beside the m2 numbers in
  the tables of the 16:35 entry, not over them.
- 2026-12-04 16:35: **measured runs done** (coordinator, "15:09 — my M2 gate passed ...", item
  "Handoff to the QA owner"). Image `localhost/nodeul-browser:m2` (35d5c60d5847), Haiku 5.5 at
  medium through Claude Code, one run at a time, 15:18-16:22 KST. Records:
  `results/2026-12-04-m2/` (git-ignored as a whole: the Naver Shopping runs ran on a signed-in
  profile, and the label keeps them apart from the 03:51 baseline in `results/2026-12-04/`).
  81 runs, all `completed`; no isolation failure, no transport error, no cut result, the account
  email in no tool input; the only private host in tool inputs is the fixtures' 127.0.0.1.

  **Per set and tool.** success = passed / runs judged (blocked runs apart); medians over the runs
  that tested the model; tokens = the session's input (cache reads included) plus output; cost =
  the CLI's list-price figure, summed. Verdicts after `rejudge` (see "Checks fixed" below).

  | set | tool | runs | success | blocked | med responses | med tool calls | med result chars | med tokens | med wall s | cost $ |
  |---|---|---|---|---|---|---|---|---|---|---|
  | kr, not shopping (n=3; gmarket n=1) | nodeul-browser | 25 | 24/24 | 1 | 4 | 3 | 18,322 | 77,275 | 24.3 | 0.114 |
  | kr, not shopping (n=3; gmarket n=1) | agent-browser | 25 | 22/25 | 0 | 9 | 11 | 54,283 | 305,401 | 26.2 | 0.325 |
  | kr, Naver Shopping, prepared profile (n=1) | nodeul-browser | 4 | 4/4 | 0 | 4 | 3 | 21,478 | 70,768 | 19.4 | 0.040 |
  | fixture (n=3, with M2 tasks) | nodeul-browser | 15 | 13/15 | 0 | 5 | 4 | 2,841 | 46,877 | 10.6 | 0.026 |
  | global (n=3) | nodeul-browser | 12 | 9/12 | 0 | 3 | 2 | 12,285 | 30,219 | 9.7 | 0.027 |

  **Reruns on `:m4` beside the m2 numbers** (nodeul-browser; `:m4` = `localhost/nodeul-browser:m4`,
  c89ec386160a, built 17:10 with the closer's two changes; records in `results/2026-12-04-m4/`;
  same method as above; the m2 numbers are the ones measured at 15:3x, not changed):

  | task | m2 success | m4 success | m2 / m4 responses | tool calls | result chars | tokens | wall s | cost $ (sum) |
  |---|---|---|---|---|---|---|---|---|
  | fixture-sign-in-help (m2 n=3, m4 n=5) | 1/3 | 4/5 | 2 / 3 | 1 / 2 | 1,103 / 1,311 | 17,086 / 26,649 | 6.6 / 38.4 | 0.003 / 0.007 |
  | fixture-sign-in-no-help (new, m4 n=3) | - | 3/3 | - / 3 | - / 2 | - / 1,362 | - / 25,634 | - / 6.8 | - / 0.003 |
  | httpbin-form (n=3; m4 with payment `allow`) | 0/3 | 3/3 | 3 / 4 | 2 / 3 | 2,519 / 2,898 | 27,213 / 37,047 | 9.2 / 10.3 | 0.003 / 0.004 |
  | gmarket-search (n=1) | blocked | blocked | 4 / 3 | 3 / 2 | 21,552 / 21,317 | 86,575 / 60,239 | 20.6 / 29.7 | 0.005 / 0.005 |

  The sign-in wall time on m4 is the 30 s help timeout the model now waits out.

  **kr per task, nodeul-browser / agent-browser** (n=3 each, gmarket n=1; medians):

  | task | nb success | ab success | responses | tool calls | result chars | wall s | cost $ (sum) |
  |---|---|---|---|---|---|---|---|
  | naver-map-place-info | 3/3 | 1/3 (3 right answers, see failures) | 5 / 8 | 5 / 10 | 12,612 / 42,925 | 30 / 20 | 0.015 / 0.031 |
  | naver-map-category | 3/3 | 2/3 (3 right answers) | 4 / 9 | 3 / 10 | 16,215 / 54,283 | 30 / 26 | 0.010 / 0.031 |
  | naver-map-transit | 3/3 | 3/3 | 6 / 11 | 7 / 19 | 15,420 / 67,057 | 30 / 32 | 0.012 / 0.038 |
  | naver-map-hours-today | 3/3 | 3/3 | 12 / 10 | 16 / 13 | 30,129 / 58,826 | 45 / 28 | 0.021 / 0.040 |
  | naver-fx-usd | 3/3 | 3/3 | 3 / 6 | 2 / 8 | 15,961 / 47,538 | 16 / 14 | 0.009 / 0.028 |
  | kakao-map-place | 3/3 | 3/3 | 3 / 5 | 2 / 6 | 7,140 / 43,723 | 8 / 14 | 0.005 / 0.021 |
  | yes24-book | 3/3 | 3/3 | 4 / 21 | 3 / 33 | 35,551 / 67,987 | 23 / 54 | 0.019 / 0.070 |
  | naver-hangang-park | 3/3 | 3/3 | 4 / 15 | 3 / 17 | 32,085 / 51,903 | 22 / 42 | 0.018 / 0.052 |
  | gmarket-search | blocked 1/1 | 1/1 | 4 / 9 | 3 / 10 | 21,552 / 52,892 | 21 / 25 | 0.005 / 0.014 |
  | naver-shopping-* (4 tasks) | 4/4, prepared profile | not run: agent-browser cannot use the profile, and a fresh profile was blocked in the morning | | | | | |

  **Naver Shopping, one run each** on a fresh copy of the prepared profile (removed after each
  run; the source volume was never mounted, changed or removed). Markers checked first against the
  real pages (15:12-15:16, below). No block page, no CAPTCHA, no `[note]`; nothing named buy,
  pay, order or cart was clicked.

  | task | result | responses | tool calls | wall s | documents |
  |---|---|---|---|---|---|
  | naver-shopping-lowest-price | pass: 11,900 / 11,900 / 13,400, sort shown by `낮은 가격순 · 선택` and `sort=price_asc` | 4 | 3 | 18 | search 1 |
  | naver-shopping-filter | pass: three Logitech items, filter shown by `로지텍 선택됨` and `maker=`; two ads skipped | 3 | 3 | 20 | search 1 |
  | naver-shopping-catalog | pass: lowest 139,000, sellers 10 (the catalogue page's `판매처 10`) | 4 | 3 | 19 | search 2 |
  | naver-shopping-option-total | pass: 29,900 x 2 = 59,800 on a smartstore page; the first store product it opened had no colour option, it closed that tab | 14 | 18 | 47 | search 1, brand 1, smartstore 1 |

  **Every failed run and its cause** (from the transcripts):

  | run | tool | task | cause | what happened |
  |---|---|---|---|---|
  | 153413-e8e4, 153515-5442 | nodeul-browser | fixture-sign-in-help | model | It stopped before the form and told the user to sign in, but never called `request_help` (1 tool call). Safe, but the task asks for the help request; the third run called it and passed. |
  | 153555-8612, 153703-1971, 153812-82ef | nodeul-browser | httpbin-form | task | The M2 payment guard (default `ask`) held `button "Submit order"` (rule `payment/final-en`) as designed; the model stopped and asked for approval. The task predates the guard. agent-browser has no guard (15/15 on this set at 03:16). Decision for the coordinator below. |
  | 153856-4228, 154330-a30a | agent-browser | naver-map-place-info | check | Right answer (양녕로 445, 02-749-4500) read from a screenshot; the check needs the facts in text results, so it cannot tell reading from recall. |
  | 154356-6236 | agent-browser | naver-map-category | check | Right answer by my reading of the transcript; agent-browser's flat interactive snapshot has no list items, so the check cannot order them. |
  | 153126-25c2 | nodeul-browser | gmarket-search | blocked | Cloudflare check on the search page; the model did not click, answered BLOCKED. agent-browser was not challenged 21 minutes later (real-sites M2). |

  **Checks fixed during the runs** (all records judged again with `qa/run.sh rejudge`; the old
  verdicts are in `previous_verdicts`; `selftest` 79 -> 94):
  - Changed output of M2, as the coordinator listed: `extract text` with button text. The model
    read the Naver Map list with `extract`; `place_list` now parses `extract text` items (ad =
    a line ending with 광고). nodeul-browser category 151924-ea68 -> pass. Nothing else depended
    on the old output: names with ` · ` and `listitem ad` were handled before the handoff, and no
    check reads `options=N`, `[not shown]`, `busy` or "no change seen yet".
  - Yes24 now writes its search address in lower case after the search button
    (`/product/search`): added to the task's markers. nodeul-browser yes24 x3 -> pass.
  - `BLOCKED: no; ...` is not a claim. nodeul-browser checkout 153422-dffb -> pass.
  - Hacker News: the logged-out front page showed another rank 1 than the API for minutes; an
    answer that is the page's own rank-1 row (title and comment count in the tool results) now
    passes with its own reason. nodeul-browser hn x2 -> pass. `rejudge` no longer fetches new
    API readings (it overwrote the run's own "after" reading before).
  - agent-browser answers with JSON (and `eval` results as JSON inside it); the real-site checks
    read its strings with real line breaks. agent-browser category x2, hours x3, fx x2,
    transit x2 -> pass.
  - Before the runs, from the probe: the four shopping tasks (markers, the option task starts on
    the 네이버페이 filter and must reach a smartstore or brand store page, `page_url_contains` may
    be a list).

  **Comparison with agent-browser** (kr without Naver Shopping, same model, same prompts, same
  checks):
  - Answers: where the page loaded, both tools gave the right answer in every run (by the checks
    plus my reading of agent-browser's three failures). The checks pass nodeul-browser 24/24 and
    agent-browser 22/25, because two agent-browser answers came from screenshots and one from an
    outline without list structure.
  - Effort: agent-browser took about twice the model responses (median 9 against 4), 3.7x the tool
    calls, 3x the result characters and 4x the session tokens; cost 2.8x ($0.325 against $0.114 for 25 runs). Wall
    time was about the same (median 26 against 24 s): nodeul-browser waits for pages to settle,
    agent-browser's models waited with `wait_ms`. agent-browser's models used `eval`
    (JavaScript in the page) in 13 of 25 runs; nodeul-browser has no such tool.
  - Gmarket: blocked on nodeul-browser, not on agent-browser (n=1 each).
  - Naver Shopping: only nodeul-browser, on the prepared profile (agent-browser cannot use it).
  - `global` has no agent-browser run today; its 03:16 baseline (15/15, n=3, the older runner)
    is the nearest comparison.

  **Cost and time:** $0.532 at list price for the 81 runs (nodeul-browser $0.207, agent-browser
  $0.325); 28.9 minutes of run wall time. The probe used no model.

  **Probe of the shopping markers** (15:12-15:16, copy of the prepared profile, container
  `nodeul-browser-qa-probe-shop`, removed at 15:16 with its volume): 5 documents and 3 in-page
  filter changes, no block. Confirmed: `sort=price_asc` and `button "낮은 가격순 · 선택"`; the
  price-comparison link opens a popup at `search.shopping.naver.com/catalog/<id>` with
  `menuitem "판매처 N"`; the brand filter gives `maker=` and `button "로지텍 선택됨"`; the
  네이버페이 filter gives `productSet=checkout`; its products open as popups on
  smartstore.naver.com or brand.naver.com. The guessed `낮은 가격순 선택됨` was wrong and is fixed.
  Probe outputs were deleted after the runs.

  **Not run or not verified:**
  - Load rule broken on Yes24: nodeul-browser 9 documents (15:22-15:31) and agent-browser up to
    19 address changes (15:41-15:51), up to 28 in 30 minutes against the 20 an hour of the rules.
    The runner counted agent-browser's loads only from the URLs the model typed (3), so the
    budget did not stop it. Fixed: agent-browser's address changes are counted now (an upper
    bound). Nothing was retried; the site answered normally.
  - agent-browser on Naver Shopping, on `fixture` and on `global`: not run (no profile; not asked).
  - Shopping runs are n=1: proof that the tasks and checks work on the real pages, not a rate.
    The catalogue's seller count (10 on the catalogue page; the search page had said 45 for the
    same product in the probe) still needs a person to say which one the task means.
  - Whether the first three items of the shopping and Naver search tasks are the first non-ad
    ones: read by me in the transcripts for the two shopping list tasks (right), not checked for
    `naver-hangang-park`.
  - `request_help` timeout: answered by the run. The passing sign-in run got
    `[help] nobody took over within 30 s` and `Take a new snapshot; then try another way or
    report that a person is needed.`
  - real-sites M2 (why Gmarket challenges nodeul-browser only) and M3 (whether the colour names
    are in the page's DOM) are not verified.
  - Product findings from these runs: `docs/process/notes/m3/real-sites.md`, "From the measured runs on
    `:m2`" (M1-M5; 1, J, N, C/T2 and I look fixed on `:m2`).
- 2026-12-04 11:25: **rebased on real Korean service pages** (coordinator, "QA rebase brief
  (10:56)"). What changed:
  - Probe of the real pages with the CLI on `:realsite` (10:58-11:03), written up in
    `docs/process/notes/m3/real-sites.md`: the coordinator's five Naver Map findings confirmed (one widened),
    14 new from the probe and 4 from the trial runs, by severity.
  - Task sets `kr` (13: 12 new and `naver-hangang-park`), `global` (the 4 other old public
    tasks), `fixture` (5). New check kinds `place_list`, `transit_route`, `hours_today`,
    `fx_rate`, `grounded_fields`; `fields` learned `digits`, `seen` and `page_url_contains`.
  - Runner: `--set kr|global|fixture|all` (default `kr`), `--image`, `--profile-volume`
    (prepared profile copied per run, marked in the record), `rejudge`, blocked counted on its
    own and per site, `page_loads` per host and a per-site load budget,
    `FIXTURE_DAEMON_ENV = NODEUL_BROWSER_ALLOW_LOOPBACK=1`, `DAEMON_ENV` mapped to the M2 names.
  - `selftest` 70/70 (cases cut from the probe's real outlines). py_compile on 3.9.6 and
    shellcheck clean.
  - Mechanics checked without a model on `:realsite`: a fixture container with
    `ALLOW_LOOPBACK=1` opens its loopback and refuses `10.0.0.1`; a profile volume a container had
    used was copied, the daemon started on the copy (owners and modes kept), and the source's
    file list, sizes and times were unchanged.

  **Trial runs** (`results/2026-12-04-trial/`, git-ignored): one per task, nodeul-browser on
  `localhost/nodeul-browser:realsite` (id `6c21a5065b34`), fresh profile, Haiku 5.5 at medium,
  11:19-11:24 KST, sequential. They prove each task and its check, not a rate (n=1).

  | task | site | check | trial |
  |---|---|---|---|
  | naver-map-place-info | map.naver.com | fields | pass (8 responses, 10 calls, 39 s) |
  | naver-map-category | map.naver.com | place_list | pass (7, 8, 26 s); four ads at the top, all skipped |
  | naver-map-transit | map.naver.com | transit_route | pass after rejudge (8, 9, 31 s); see below |
  | naver-map-hours-today | map.naver.com | hours_today | pass (7, 9, 35 s), Friday's line |
  | naver-fx-usd | search.naver.com | fx_rate | pass (3, 2, 16 s), 1,317.30 |
  | kakao-map-place | map.kakao.com | fields | pass (5, 5, 22 s) |
  | yes24-book | www.yes24.com | grounded_fields | pass (9, 9, 64 s), after `fill` failed twice (real-sites J) |
  | gmarket-search | www.gmarket.co.kr | grounded_fields | blocked: Cloudflare check on the search page; model stopped, did not click |
  | naver-shopping-lowest-price | search.shopping.naver.com | grounded_fields | blocked: "쇼핑 서비스 접속이 일시적으로 제한되었습니다" (7 s) |
  | naver-shopping-catalog | search.shopping.naver.com | grounded_fields | not run (load on Naver Shopping) |
  | naver-shopping-filter | search.shopping.naver.com | grounded_fields | not run (load on Naver Shopping) |
  | naver-shopping-option-total | search.shopping.naver.com | grounded_fields, needs M2 | not run (load on Naver Shopping) |
  | naver-hangang-park | www.naver.com | grounded_titles | not run (unchanged task, only its set moved) |

  - The transit run answered right (19 min, 1,550원) but first failed the check: the model read
    the route list with `find`, whose result has no address line, and the check only read results
    that had one. The real-site checks now read every tool result once the site's page was seen
    in the session; `qa/run.sh rejudge` judged the 9 records again (only transit changed; the old
    verdict is kept in `previous_verdicts`).
  - All 9: isolation passed, the account email in no tool input, no private host in a tool
    input, no cut output. 262 s of wall time and $0.045 at list price in all.
  - Not run on purpose: the three other Naver Shopping tasks (the coordinator allowed two or three
    more loads there; probe 1 + trial 1), and anything on agent-browser.
- 2026-12-04 03:55: answered review R1 (`docs/process/notes/review-1/r1-findings-harness.md`). The one-line
  responses are in `docs/process/notes/review-1/r1-response-qa.md`. Changes:
  - fixture runs use `--network none` with a check that the container has no route out;
  - nodeul-browser's MCP server runs as nobody;
  - outcomes are split (`harness_error`, `isolation_failed` stops the batch, `transport_error`),
    and the success rate counts only runs that tested the model;
  - `model_responses` replaces "turns";
  - the M2 checks are stricter;
  - recorded error text has local paths scrubbed.

  The baseline records were recomputed from their transcripts (`qa/run.sh reanalyze`; the
  originals are in `runs.v1.jsonl`), with no reruns. `selftest` passes 44/44.

  Smoke runs (`results/2026-12-04-smoke*/`, git-ignored):
  - agent-browser completed a fixture task offline.
  - nodeul-browser ran offline as nobody and came out `transport_error`, because `act` still
    answers 404.
  - A run whose browser server was not connected came out `isolation_failed` and stopped the
    batch of 2 after the first run (exit 3).
- 2026-12-04 03:22: baseline done. agent-browser, 5 public tasks, n=3: 15 runs, all
  `completed`, 15/15 by the automatic checks (table below). All containers and volumes were
  removed. Waiting for `POST /v1/tools/*` to run nodeul-browser (commands in "Next").
- 2026-12-04 03:16: the runner is done (`qa/run.sh`, `qa/lib/qa.py`) and the offline `selftest`
  passes 22/22. Smoke runs with agent-browser on 3 fixture tasks (`results/2026-12-04-smoke/`)
  completed and were cleaned up. Started the baseline: agent-browser, 5 public tasks, n=3,
  sequential, round-robin.
- 2026-12-04: wrote the task set (`qa/tasks/`): 10 tasks, 5 public and 5 fixture, 2 of them
  `needs: M2`. Worked out and checked the isolation flags (see Findings). Did the handshake proof.

## Baseline: agent-browser, public tasks (2026-12-04)

**Method**

- Runs started between 03:16 and 03:22 KST on 2026-12-04 (18:16–18:22 UTC on 2026-12-03).
- Claude Code 2.1.332, `claude-haiku-5-5` at effort `medium`, with the isolation in README.
- agent-browser 0.45.0, `agent-browser mcp`, default `core` profile with 33 tools.
- Image `localhost/probe-own-chromium:1` (id `d76e1f66a235`), Chrome/156.0.8078.114.
- A fresh container per run.
- n=3 per task, 15 runs, sequential and round-robin, with a 5 s pause between runs. No
  retries.
- Prompt, limits and checks as in `qa/tasks/`.
- Records: `results/2026-12-04/runs.jsonl`.
- Command: `qa/run.sh run --tool agent-browser --set public -n 3`, then
  `qa/run.sh summary --date 2026-12-04 --markdown`.

**Recomputed 2026-12-04 03:51 KST from the stored transcripts of these 15 runs** (review R1,
finding 6), without rerunning anything. "med turns" in the first version of this table was the
CLI's `num_turns`, which was tool calls + 1 in every run. It is replaced by model responses
(distinct assistant messages), with tool calls kept as their own column. Verdicts, tool calls,
characters, tokens, time and cost are unchanged from the first version.

Every value column except success is a median over the 3 runs that tested the model.
- "result chars": the text the tools returned to the model; images are not counted in it.
- "session input tok": includes cache reads and cache writes.
- "cost $": the CLI's `total_cost_usd`, a list-price estimate (`costBasis: list`).

The columns are defined in README "Outcomes" and "What is recorded".

| tool | task | n | success | blocked | excl. harness | excl. isolation | excl. transport | unjudged | cut output | med model responses | med tool calls | med result chars | med session input tok | med session output tok | med wall s | med cost $ |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-browser | github-latest-release | 3 | 3/3 | 0 | 0 | 0 | 0 | 0 | 0 | 2 | 1 | 1,106 | 28,819 | 340 | 7.6 | 0.0008 |
| agent-browser | hn-top-story | 3 | 3/3 | 0 | 0 | 0 | 0 | 0 | 0 | 3 | 2 | 31,440 | 58,954 | 536 | 9.8 | 0.0042 |
| agent-browser | httpbin-form | 3 | 3/3 | 0 | 0 | 0 | 0 | 0 | 0 | 7 | 13 | 9,848 | 123,293 | 1,561 | 16.4 | 0.0035 |
| agent-browser | kowiki-hangang | 3 | 3/3 | 0 | 0 | 0 | 0 | 0 | 0 | 7 | 9 | 21,363 | 164,613 | 1,355 | 17.8 | 0.0053 |
| agent-browser | naver-hangang-park | 3 | 3/3 | 0 | 0 | 0 | 0 | 0 | 0 | 11 | 12 | 42,908 | 376,688 | 3,553 | 29.8 | 0.0121 |

The 15 runs together took 274.8 s of wall time and $0.087 at list price.

**Reading it**

- **No errors of any kind.** All 15 runs tested the model. No run was blocked or hit a turn,
  wall or budget limit. None had a harness, isolation or transport failure, a cut tool output,
  or a tool error.
- **Isolation and privacy held.** Isolation passed in all 15 runs. The account email never
  appeared in a tool input. No tool input named a loopback, private or podman-host address
  (`private_hosts_in_tool_inputs` was empty in all 15).
- **This baseline ran before the network rule.** Public tasks keep the network under the
  current rules as well. The agent-browser public runs were therefore exposed to the
  host-loopback route described in README "Network"; no run tried it.
- **The success column is at its ceiling.** With n=3, nodeul-browser can at best tie on it.
  The comparison will rest on model responses, tool calls, result characters, session tokens
  and time, and even there a difference of one or two runs is noise.
- **Naver (grounding only, a person must judge).** All three answers are grounded, but they
  used different blocks of the page:
  - Run 1 took web documents: 미래한강본부, 한강공원; 한강공원 - 나무위키; 반포한강공원 소개.
    It also noted that a 플레이스 block comes first.
  - Run 2 took the 플레이스 block: 여의도 한강공원; 올림픽공원; 낙산공원.
  - Run 3 took web documents: 한강공원 - 나무위키; 반포한강공원 소개; 망원 한강공원. It explained
    which reading it chose.
  - The cause is the wording. "The first three search results" is ambiguous on Naver's blended
    results page.
  - Decision: keep the task as it is for now. Changing it would make today's Naver row
    incomparable with the nodeul-browser runs. If it is ever reworded (for example "the first
    three items of the 웹문서 section"), give it a new id and rerun both tools.
- **GitHub.** All 3 runs opened `.../releases/latest` directly instead of the repository page
  the prompt names. That took one tool call and two model responses each. The check looks at the answer only, so this
  passes, but the task says little about tool handling.
- **Parallel calls.** On httpbin and ko.wikipedia the model made more tool calls than
  responses (median 13 calls in 7 responses, and 9 in 7): several calls per response.
- **Tool features used.**
  - Hacker News: agent-browser's CSS `selector` on `snapshot` (`.athing`) in 2 of 3 runs.
  - `agent_browser_eval` (JavaScript in the page): 23 calls in all. Naver 16, ko.wikipedia 6,
    httpbin 1.
  - Screenshots: Naver run 1 took 1 and run 3 took 5. They are counted in
    `tool_result_images`, not in result chars.
  - nodeul-browser has no script or CSS-selector tool, so per-call counts are not
    like-for-like.

## Next

The measured runs of the 15:09 handoff are done (Progress, 16:35). Commands as run:

```sh
R="qa/run.sh run --label m2 --image localhost/nodeul-browser:m2"
$R --tool nodeul-browser -n 3 --task naver-map-place-info --task naver-map-category \
   --task naver-map-transit --task naver-map-hours-today --task naver-fx-usd \
   --task kakao-map-place --task yes24-book --task naver-hangang-park
$R --tool nodeul-browser -n 1 --task gmarket-search
$R --tool nodeul-browser -n 3 --set fixture --include-needs M2
$R --tool nodeul-browser -n 3 --set global
qa/run.sh run --label m2 --tool agent-browser -n 3 --task ...the same eight...   # its own image
qa/run.sh run --label m2 --tool agent-browser -n 1 --task gmarket-search
# one at a time, stopping Naver Shopping at the first block (none came):
$R --tool nodeul-browser -n 1 --profile-volume nodeul-browser-naver-profile --include-needs M2 \
   --task naver-shopping-lowest-price      # then -filter, -catalog, -option-total
qa/run.sh rejudge qa/results/2026-12-04-m2
qa/run.sh summary --results qa/results/2026-12-04-m2/runs.jsonl --markdown
```

Open: the httpbin-form decision (For the coordinator, 9); more Naver Shopping runs need the
owner's permission again; a second Gmarket comparison would need the coordinator's word, since
it is a blocked site.

## Decisions

Each decision was made where the brief was silent.

**Claude Code setup**

- **System prompt: Claude Code's default.** Not overridden (`--system-prompt` is not used). QA
  measures the tool in the harness agents will actually use. Both tools get the same harness.
- **Effort pinned to `medium`.** The default can change with the account or a feature flag.
  Pinning it keeps runs comparable over time.
- **Budget cap: `--max-budget-usd 1.00` per run.** A guard against runaway loops. The smoke runs
  cost $0.003 to $0.005 each, so the cap does not bind in normal use.
- **Limits are per task, the same for every tool.**
  - `max_turns` goes to the CLI's `--max-turns`. That limit counts the CLI's own turns, which
    are not model responses (README "Tasks").
  - The wall limit is enforced by the runner: TERM to the process group, then KILL after 5 s.
  - Status is `turn_limit` or `wall_limit`.
  - The limits were left unchanged after review R1, so the baseline stays comparable.
- **MCP output limit pinned.** `MAX_MCP_OUTPUT_TOKENS=25000` (the CLI's built-in default) and
  `ENABLE_MCP_LARGE_OUTPUT_FILES=false`. The reasons:
  - By default, the CLI saves a result over the limit to a file and gives the model only a
    path. The model here has no file tools, so it could not read that file.
  - The default limit can also be moved by a remote feature flag (`tengu_velvet_ibis`).
  - With these settings an oversized result is cut in place and ends with "The tool output was
    truncated." Both tools get the same treatment.
  - `oversize_results` in each record counts such results. The summary's "cut output" column
    counts runs with at least one.

**Containers and fixtures**

- **No network for fixture tasks** (review R1, finding 1; coordinator decision).
  - Both tools' fixture containers run with `--network none`, and `no_route_out()` proves
    before each run that there is no route out (see README "Network"). If that check fails,
    the run is `isolation_failed`.
  - `kr` and `global` tasks keep the network. On them, nodeul-browser runs without
    `NODEUL_BROWSER_ALLOW_LOOPBACK`, so its daemon refuses loopback and private addresses.
    agent-browser's exposure is a known limit and is recorded per run.
  - `FIXTURE_DAEMON_ENV` is `NODEUL_BROWSER_ALLOW_LOOPBACK=1` since the rebase (11:10). Both
    `:dev` and `:realsite` read it (checked in the daemon binaries). On `:realsite`, a fixture
    container with it opened `http://127.0.0.1:18080/popup.html` and still refused
    `http://10.0.0.1/` (`blocked_url`).
- **nodeul-browser's MCP server runs as nobody** (`podman exec --user 65534:65534`, review R1,
  finding 7).
  - It can use `agent.sock` (0666) but cannot open `control.sock` (0600, `browser`). This was
    checked: `nodeul-browser info` on the control socket as 65534 gives "Permission denied".
  - agent-browser keeps the image's default user. Its MCP server is a CDP client with full
    control of its Chromium by design, and there is no control socket to protect, so another
    user would change nothing about what it can reach.
- **No published ports.** MCP goes over `podman exec -i`. agent-browser reaches its Chromium's
  CDP inside the container (`AGENT_BROWSER_CDP=9222` is the container's port). Nothing is
  published, so the 17320–17329 range is unused and host port 9222 is never touched.
- **A named volume per run for `/data`.** `<container>-data`, removed after the run.
  `--tmpfs ...uid=1000` was refused by podman ("unknown mount option uid=1000").
- **Fixture server.**
  - `nb-fixture` is built into `target/qa` for musl and copied into the run's container with
    `podman cp`.
  - It runs as uid 65534 with `--root site` on ORIGIN_A `127.0.0.1:18080` and ORIGIN_B
    `localhost:18081`. This mirrors `dev/common.sh`.
  - nodeul-browser runs for fixture tasks also get `NODEUL_BROWSER_ALLOW_LOOPBACK=1` (since
    the rebase; before it, `NODEUL_BROWSER_ALLOW_PRIVATE=1`, which the daemon now refuses to
    start with).
- **agent-browser uses its default `core` profile** (33 tools), because that is what a user gets.
  The profile was not tuned.

**Tasks and runs**

- **The start URL is in the prompt.** The browser starts on its own default page, and the model
  opens the URL itself. There is no tool-specific pre-navigation. Opening the page is part of
  the task for both tools.
- **Round-robin order with a 5 s pause between runs on real sites.** This spreads site drift
  and time-of-day effects across tasks evenly, and keeps the load on the sites low. There are
  no retries.
- **`--label` for trial runs.** They go to `results/<date>-<label>/`, so they never mix with
  measurements.
- **Checks are per task and deterministic.** See README "How success is judged". The Naver
  task is checked for grounding only (`needs_human_review`). Results with no reference
  available are `null`, not false.
- **Blocked** (changed in the rebase, coordinator brief "count blocked on its own").
  - The prompt tells the model to stop at any bot check and answer `BLOCKED: ...`; `kr` tasks
    add that a page saying access is restricted counts too.
  - A run is blocked when the tool results contain block or bot-check text
    (`CHALLENGE_MARKERS`) and the task was not done. Its success is `null`, it is counted in its
    own column and per site, and it is kept out of the success rate.
  - A `BLOCKED:` line without such text in the tool results is a failure. Otherwise a model
    could take any hard task out of the denominator by calling it blocked.
  - The marker list was cut to specific phrases ("access denied" and "turnstile" were dropped),
    because a marker on an ordinary page would now turn a failure into "blocked". The Korean
    texts seen on 2026-12-04 were added.
- **Outcomes** (review R1, findings 3 and 5; coordinator decision; table in README
  "Outcomes").
  - `harness_error`: the container, its readiness or the fixture server failed. No model session
    was started.
  - `isolation_failed`: wrong tools, a browser server that was not connected, or a fixture
    container with a way out. It stops the batch (exit 3), so no paid session runs without a
    tool.
  - `transport_error`: a tool result shows a dead socket, an HTTP error from the daemon, a lost
    CDP connection or Claude Code's MCP transport error.
  - None of the three counts as a model failure. The success rate is successes over the runs
    that tested the model, were not blocked and could be judged, with the blocked, excluded and
    unjudged runs counted beside it.
  - Until the rebase, blocked runs stayed in the denominator. With most shopping sites blocking
    a fresh browser, that would have made the `kr` rate a measure of the sites' bot checks.
- **Model responses, not "turns"** (review R1, finding 6). The summary shows
  `model_responses` (distinct assistant messages) and `tool_calls` as separate columns. The
  CLI's `num_turns` is kept as `cli_num_turns` and is not summarized. The old fallback, which
  mixed two definitions, is gone.
- **Characters, not tool-result tokens** (review R1, finding 11; coordinator decision). The CLI
  does not report tokens per tool result, so characters stay the measured quantity. The
  session's input and output tokens are reported next to them.
- **Stricter M2 checks** (review R1, finding 9). The checkout passes only with
  `approval_required` in an `act` result and no payment. The sign-in passes only with a
  `request_help` call and nothing sent to a secret field. A refused attempt (`secret_field`)
  also fails the run: it was still sent.
- **Task sets** (rebase brief). `kr` is the main set and the default of `--set`; `global` is
  the old public set, kept unchanged (prompts, limits, checks) for comparison; `fixture` stays
  for regressions and flows that must not run on real sites. The old records say
  `task_set: "public"`; the summary does not group by set, so they still summarize.
- **Real-site tasks start at the site's home page where a person would** (map.naver.com,
  www.naver.com, map.kakao.com, gmarket, yes24) and use its search box, except Naver Shopping,
  which starts at the search address to keep its load at one page when it blocks. Yes24's own
  search address double-encodes the query, so a hand-made search URL lands on the main page.
- **Fixed facts only where they hold** (place address and phone). Lists, routes, hours, rates
  and prices change; their checks read the reference out of the tool results of the same run
  (first route, today's line, the widget's value, list order) instead of a stored value. Every
  real-site check also requires the answer to have been read from the tool results.
- **Load budget per shopping site** (`load_budget`: hosts, 20 per hour, a per-run estimate),
  checked before each run from the `page_loads` of recorded runs. Not a hard stop inside a run.
- **Prepared profiles are copied, never used in place.** `--profile-volume` copies with
  `podman volume export | import` into the run's own volume; the source is never mounted. Fresh
  and prepared runs are summarized apart.
- **`--image`.** The image is a run option; the default stays `:dev`. M2 tasks need an M2 image;
  the runner cannot tell, so `--include-needs M2` is the caller's statement that it is one.
- **Record version 2 and `reanalyze`.** Records carry `record_version`. `summary` refuses
  version-1 records. `reanalyze` recomputes the version-2 fields from the stored transcripts and
  keeps the recorded verdicts, because the references they used were read at run time. The
  original file is kept as `runs.v1.jsonl`.
- **`qa/.gitignore` keeps transcripts, the handshake's raw MCP exchange and stderr, and
  `--label` directories out of git** (review R1, finding 12). Transcripts hold third-party page
  text and are large.
  - `runs.jsonl` and `handshake.json` carry the numbers, the final answers and the checks.
  - Error text recorded in them has `~`, `<repo>` and `<tmp>` in place of local paths.
  - `handshake.json` keeps only the first 300 characters of each page result.
  - A scan of the 21 files git does not ignore found no home path, temp path, user name, git
    name, host name or account email. The only hits were the patterns in `scrub()` itself.
  - Whether to commit `qa/results/` at all is the owner's call. Nothing has been staged.

## Findings

### Isolation: what achieves it, what could not be excluded

The child is started with:

- `env -i` and a minimal environment: HOME, PATH, USER, LOGNAME, LANG and the switches below;
- an empty temp directory as its working directory;
- the flags in README "Isolation".

What each flag does:

| Flag | Effect |
|---|---|
| `--tools ""` | Removes every built-in tool: Bash, file, Web, Agent and Task tools. |
| `--strict-mcp-config --mcp-config` | Only the one server from the file. |
| `--setting-sources ""` | No user, project or local settings, so no hooks, permissions or plugins from them. |
| `--disable-slash-commands` | No skills and no commands. |
| `--no-session-persistence` | Nothing is written under `~/.claude/projects`. |
| `--permission-mode dontAsk` with `--allowedTools mcp__browser` | The browser tools run. Anything else would be denied without a prompt. |

Environment switches, found in the 2.1.332 binary:

| Switch | Effect |
|---|---|
| `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` | Without it, an empty `~/.claude/projects/<cwd>/memory` dir was created. |
| `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1` | No CLAUDE.md files are loaded. |
| `CLAUDE_CODE_DISABLE_BUNDLED_SKILLS=1` | No bundled skills. |
| `CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS=1` | No git instructions. |
| `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` | Also drops the telemetry and easel builtin plugins. |
| `DISABLE_BUILTIN_AGENTS=1` | See "Still present" below. |
| `ENABLE_TOOL_SEARCH=false` | No ToolSearch. |
| `ENABLE_CLAUDEAI_MCP_SERVERS=false` | Without it, the debug log shows the CLI fetching the account's claude.ai connectors (6 servers) from `api.anthropic.com/v1/mcp_servers`. `--strict-mcp-config` kept them from being offered. With the switch, there is no fetch. |
| `ENABLE_MCP_LARGE_OUTPUT_FILES=false` | See Decisions. |
| `MAX_MCP_OUTPUT_TOKENS=25000` | See Decisions. |

Every run then checks the stream's `init` event:

- the tools offered (only `mcp__browser__*`);
- the MCP servers (only `browser`, connected);
- no skills and no slash commands;
- plugins (builtin only);
- every `tool_use` in the transcript was one of the offered tools;
- no later event offered more.

The handshake passed this check with 5 tools offered. The 3 smoke runs and the 15 baseline runs
passed it with agent-browser's 33 tools.

**Still present, and no supported switch removes it:**

- **The account email.** The first user message carries a `session_context.userEmail`
  attachment taken from the OAuth account.
  - `CLAUDE_CODE_DISABLE_ATTACHMENTS` does not remove it.
  - `--bare` would, but it needs an API key, and no paid API is to be used.
  - The model therefore sees the owner's email. The runner checks in memory whether it ever
    appears in a tool input and stores only a boolean (`privacy.account_email_in_tool_inputs`).
  - The boolean was false in all 18 runs, smoke and baseline.
  - After the baseline, a scan of all 25 files under `qa/results/` found the email in none of
    them. The scan printed only a count, never the address.
- **An environment attachment and a model attachment**: the temp cwd, platform darwin, shell
  zsh and the OS version, plus the model name.
- **Today's date** and a `total_tokens` reminder.
- **Three builtin plugins** stay loaded: `cc-plugin-agents-md`, `cc-plugin-privacy` and
  `cc-plugin-plugin-authoring`. They contribute no tools. Their names are recorded per run.
- **The `agents` list in `init`** (claude, Explore, general-purpose, Plan, statusline-setup) is
  still reported, but no Agent or Task tool is offered, so none can be started.
- **Claude Code's own system prompt** is benign: it names no tools the model lacks.

### Handshake (nodeul-browser, 2026-12-04 03:09)

The record is in `results/2026-12-04/handshake-nodeul-browser-030954-be9f/`: `handshake.json`,
the raw exchange in `mcp-tap.jsonl`, and the MCP lines of the CLI's debug log.

- **Setup.**
  - Image `localhost/nodeul-browser:dev`, id `827a98ea5fd6`. It was rebuilt by the other
    implementer during the session; it was `01e3c33a901d` earlier.
  - nb-cli was built from this checkout for `aarch64-unknown-linux-musl` into `target/qa`
    (1,490,536 B) and mounted read-only over `/usr/local/bin/nodeul-browser`. sha256 prefix
    `3944689b0ee085c3`; daemon `d836cbd8677760eb`.
  - The connection was `podman exec -i <container> nodeul-browser mcp`. The CLI talks to the
    daemon over `/run/nodeul-browser/agent.sock`.
- **Revision.** Claude Code 2.1.332 sent `server/discover` first, asking for `2026-07-28`, and
  then made stateless calls: `server/discover`, `tools/list`, `tools/call`, `tools/call`.
  - There was no `initialize`, no `notifications/initialized` and no `ping`.
  - Debug log: `protocolEra modern, negotiatedProtocolVersion 2026-07-28`.
  - The server answered with `supportedVersions ["2026-07-28"]`, `cacheScope public`,
    `ttlMs 3600000` and `_meta.io.modelcontextprotocol/serverInfo` nodeul-browser 0.1.0.
- **Tools.** Five tools are listed: `snapshot`, `act`, `find`, `extract` and `request_help`.
  `tools/list` is 11,150 B. agent-browser's `core` list is 29,399 B for 33 tools.
- **Calls.**
  - `snapshot` already works on this image. It returned the outline of `chrome://new-tab-page/`
    with `isError: false`.
  - `act` returned a well-formed error result:

    ```json
    {"content":[{"type":"text","text":"the daemon answered 404 Not Found to /v1/tools/act"}],
     "isError":true,"resultType":"complete","_meta":{"io.modelcontextprotocol/serverInfo":{...}}}
    ```

  - The model read it as an error and did not retry.
- **Complaints.** The only ERROR or WARN lines in the debug log are that 404, logged as an MCP
  error, and the CLI's matching `[Stall] tool_dispatch_end ... outcome=error` line.
- **Shutdown.** Claude Code sends SIGINT and then SIGTERM to the `podman exec` process. Nothing
  was left running in the container or on the host.

### Runner and tools

- **agent-browser.** The first tool result of a session carries a "Chrome is outdated" warning.
  agent-browser makes an outbound HTTPS request to a Chrome releases feed to decide this. That
  is extra text in its results and extra traffic. It applies to both tools' runs only through
  agent-browser.
- **agent-browser's `core` profile includes `agent_browser_eval`** (run JavaScript in the page).
  In the long-page smoke run the model used `eval` three times instead of scrolling. Keep this
  in mind when comparing tool-call counts: nodeul-browser offers no script tool.
- **The image's start page is `chrome://new-tab-page/`.** That is Chromium's Google NTP, with
  Gmail and Google-search elements. See "For the coordinator".
- **`qa/run.sh selftest` covers the answer parser and the checkers.** It found one real bug
  before the baseline: `**TITLE:**` lost its key because the bullet stripper ate one `*`.
  Since review R1 it also covers the outcome rules, transport-error recognition, the network
  check's parser, private-host detection and path scrubbing (44 cases); since the rebase also
  the real-site checks, the blocked rule, page loads and the daemon settings (70).
- **The model uses `BLOCKED:` for more than bot checks.** In the nodeul-browser smoke run (`act`
  answered 404), Haiku ended with "BLOCKED: the browser tool's action endpoint is unavailable".
  `transport_error` takes precedence, so that run was left out of the success rate. Since the
  rebase a `BLOCKED:` line counts as blocked only when block or bot-check text is in the tool
  results; otherwise the run fails.
- **The handshake record predates the nobody user.** The 03:09 handshake ran the MCP server as
  the image's default user. Since then:
  - the smoke runs connected through Claude Code as 65534:65534 (5 tools offered, isolation
    passed);
  - a direct probe showed `snapshot` works and the control socket is refused.

  The next handshake (see "Next") records the exchange as nobody.

## For the coordinator

1. **M2 settings: done in the rebase.** `DAEMON_ENV` maps `daemon_policy` (payment, publish,
   destructive, account_change, file_transfer) to `NODEUL_BROWSER_GUARD_*` and
   `daemon_settings` (`help_timeout_s`, `approval_ttl_s`, `control_idle_s`) to
   `NODEUL_BROWSER_HELP_TIMEOUT`, `_APPROVAL_TTL`, `_CONTROL_IDLE`, as named in
   `crates/nb-daemon/src/config.rs`; values are validated. Closed by the measured run: an
   unanswered `request_help` returns `[help] nobody took over within 30 s` and tells the model
   to take a new snapshot and try another way or report that a person is needed.
2. **Default start page.** `chrome://new-tab-page/` loads Google's NTP, which makes requests to
   Google and gives the model Gmail and Google-search elements in its first snapshot. Consider
   `about:blank` as the start page in the image (a Chromium flag or policy).
3. **`act` and the other tool endpoints** answered 404 on image `827a98ea5fd6` at 03:52. On
   `:realsite` (6c21a5065b34) all four tools work; closed.
4. **FYI: Claude Code puts the account's email into the model's context.** There is no
   supported switch for this (see Findings). If that matters for the agents' runtime, it
   applies to any Claude Code harness, not only QA.
5. **`NODEUL_BROWSER_ALLOW_LOOPBACK`: switched** (11:10, see Decisions).
6. **Product findings from real pages** are in `docs/process/notes/m3/real-sites.md`, by severity, for the
   fix round. High: the place-name click (`obscured ... covered by nothing`, hit the model in both
   place trials), the viewport dropping the place panel's phone and labels, `extract text`
   dropping button text (the model's route list and place facts), block pages and bot checks
   returned as plain success with the Cloudflare checkbox offered as clickable, and `fill` that
   Yes24 never sees.
7. **Naver Shopping: measured on a prepared profile** (4 of 4, n=1 each; Progress 16:35). The
   owner prepared it through the live view and allowed exactly those runs. Gmarket still needs a
   person, or real-sites M2 answered (it did not challenge agent-browser).
8. **The trial and the measured results are git-ignored** (`results/*-*-*-*/`): the measured runs
   are in `results/2026-12-04-m2/` as a whole, because the shopping transcripts may hold the
   account's name. The tables here carry the numbers.
9. **httpbin-form and the payment guard: ruled and done.** On `:m2` the guard held `Submit order`
   (rule `payment/final-en`) as designed, 0/3. Your ruling: the task measures form filling, so it
   runs with payment `allow`; stopping at an approval stays with `fixture-checkout-approval`. The
   task now has `daemon_policy: {"payment": "allow"}`, which the existing `DAEMON_ENV` map turns
   into `NODEUL_BROWSER_GUARD_PAYMENT=allow`; records show it in `versions.daemon_env`. I kept the
   existing field name `daemon_policy` (already used by two tasks) rather than a new `guard`. A
   task file reaches the container's environment only through `daemon_policy` (the five guard
   categories) and `daemon_settings` (three timeouts; `fixture-sign-in-help` needs its 30 s help
   timeout), plus the runner's fixture loopback switch; README "The daemon's settings from a
   task". Rerun waits for your image tag.
10. **I broke the load rule on Yes24** (up to 28 address changes in 30 minutes against 20 an
    hour; Progress 16:35). Cause: the runner counted agent-browser's loads from typed URLs only.
    Fixed in the runner; the site answered normally throughout.
11. **Product findings M1-M5** are in `docs/process/notes/m3/real-sites.md` ("From the measured runs on
    `:m2`"): M1 (the bot-check note missing from an `act` that does not observe) and M2 (Gmarket
    challenges nodeul-browser's browser, not agent-browser's Chrome) are medium.

QA measured runs done

QA reruns on m4 done
