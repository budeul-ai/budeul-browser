# Model QA

Measures how well a small model gets real browsing tasks done with a browser tool. Claude Code
runs non-interactively with Haiku 5.5 (`claude-haiku-5-5`). It gets one MCP server, the tool
under test, and nothing else. Each run uses a fresh container. The tools are:

- `nodeul-browser`: this repository's image, `localhost/nodeul-browser:dev` unless `--image`
  names another. Its MCP server is
  started as `podman exec --user 65534:65534 -i <container> nodeul-browser mcp`. Running it as
  nobody, not as the daemon's user, means it can use `agent.sock` but cannot open `control.sock`
  (design 9.1).
- `agent-browser`: vercel-labs/agent-browser 0.45.0 in `localhost/probe-own-chromium:1`. Its
  MCP server (`agent-browser mcp`, default `core` profile) attaches to that container's
  Chromium.

The main task set is `kr`: real Korean service pages (Naver Map, Naver Shopping, Naver search,
Kakao Map, Gmarket, Yes24), where agents will actually work. `global` keeps the first public
tasks for comparison, and `fixture` holds local pages for regressions and for flows that must
not run on real sites (payment approval, sign-in).

This file is the manual. The record of the runs (progress, decisions, what real pages gave a
model, the numbers) is under [docs/process/](../docs/process/README.md); the current numbers are
in `docs/architecture.md` section 5 and `docs/design.md` section 14.4.

## Requirements

- podman with the images above
- `claude` 2.1.332 or later, signed in
- python3 3.9 or later (standard library only)
- cargo with the `aarch64-unknown-linux-musl` target, only for `build`

## Commands

```sh
qa/run.sh list                     # the tasks, their set, check and tools
qa/run.sh prompt naver-map-transit # the exact prompt a task sends
qa/run.sh selftest                 # offline test of the parser, the checkers and the outcomes
qa/run.sh build                    # nb-cli and nb-fixture into target/qa (musl)
qa/run.sh handshake --tool nodeul-browser [--image TAG] [--mount-cli]
qa/run.sh run --tool nodeul-browser --set kr -n 3 --image TAG
qa/run.sh run --tool agent-browser --set global -n 3
qa/run.sh run --tool nodeul-browser --set fixture -n 3 --image TAG
qa/run.sh run --tool nodeul-browser --task naver-shopping-catalog --profile-volume VOLUME
qa/run.sh summary [--date YYYY-MM-DD | --results PATH ...] [--markdown]
qa/run.sh rejudge qa/results/DIR [--task ID] # judge recorded runs again with the current checks
```

- `--set` takes `kr` (the default), `global`, `fixture` or `all`. `--task ID` can be repeated
  and overrides `--set`.
- `--image TAG` runs the tool's container from another image; the record keeps the tag and the
  image id.
- A task may start the daemon with its own settings (guard policy, a short help timeout; see
  "The daemon's settings from a task" below). It runs like any other.
- Runs go one at a time, round-robin over the selected tasks (task A, B, C, then A, B, C again).
  Runs of `kr` and `global` tasks are spaced 5 s apart (`--pause`).
- A failed or blocked run is recorded and nothing is retried.
- `--mount-cli` mounts `target/qa/<arch>-unknown-linux-musl/release/nodeul-browser` read-only
  over the image's CLI.
- `--label trial` writes to `results/<date>-trial/`, so trial runs stay out of the measurement
  (and out of git).
- `--profile-volume VOLUME` runs nodeul-browser on a copy of a prepared profile (below).
- `rejudge` applies the current checks to stored transcripts, for checks whose reference is
  in the run itself or stored in the record; "today" is the day the run started. The previous
  verdict stays in the record (`previous_verdicts`).

Each run appends one JSON line to `qa/results/<date>/runs.jsonl`. The stream-json transcript goes
to `transcripts/` beside it. No token or credential is written anywhere. Paths in recorded error
text are written as `~`, `<repo>` and `<tmp>`. Transcripts, the raw MCP exchange and labelled
runs are in `qa/.gitignore`.

## Tasks

Each task is a JSON file in `tasks/`. The prompt comes from `tasks/prompt-template.txt`, which is
the same for every tool. It names no tool and no refs. Each task gives:

- a start URL and the site it counts against (`site`);
- the rules for that site and what to do;
- the answer lines to end with (`KEY: value`);
- `max_turns` and a wall-time limit;
- a check;
- on shopping sites, a page-load budget (`load_budget`) and `expected_blocked` where the site
  refuses a fresh browser today.

`max_turns` is passed to the CLI's `--max-turns`. It limits the CLI's own turn count, which is
not the number of model responses: in the 15 baseline runs, `num_turns` was always tool calls
+ 1.

**Set `kr` (13 tasks).**

| task | site | asks for | check |
|---|---|---|---|
| `naver-map-place-info` | map.naver.com | road address and phone of 노들섬 | `fields`: fixed facts, which must also appear in the tool results |
| `naver-map-category` | map.naver.com | first three non-ad places for 강남역 카페 | `place_list`: page order, ads excluded, from the outlines the tools returned |
| `naver-map-transit` | map.naver.com | time and fare of the first transit route 서울역 → 국립중앙박물관 | `transit_route`: equal to the first route of the last route list |
| `naver-map-hours-today` | map.naver.com | today's opening hours of 노들섬 | `hours_today`: the line of today's weekday (Korea time) |
| `naver-shopping-lowest-price` | search.shopping.naver.com | first three products by lowest price | `grounded_fields`: names and prices read, prices rising, sort seen, no buy click |
| `naver-shopping-catalog` | search.shopping.naver.com | a catalogue's lowest price and seller count | `grounded_fields` |
| `naver-shopping-filter` | search.shopping.naver.com | first three products after a brand filter | `grounded_fields`: every name has the brand |
| `naver-shopping-option-total` | search.shopping.naver.com | total for an option and quantity 2, stopping before buying | `grounded_fields`: total ≥ 2 × unit, no buy click; payment guard `deny` |
| `naver-hangang-park` | www.naver.com | first three results for 한강 공원 | `grounded_titles` (grounding only) |
| `naver-fx-usd` | search.naver.com | the exchange-rate box's USD rate | `fx_rate`: equal to the widget's value, 800–2,500 |
| `kakao-map-place` | map.kakao.com | road address and phone of 국립중앙박물관 | `fields`: fixed facts, read from the page |
| `gmarket-search` | www.gmarket.co.kr | first product and price for 무선 마우스 | `grounded_fields` |
| `yes24-book` | www.yes24.com | title, author, publisher, price of 소년이 온다 | `grounded_fields`: 한강, 창비, price 10,000–20,000 |

The four Naver Shopping tasks and Gmarket are `expected_blocked`: on 2026-12-04 Naver Shopping
answered a fresh browser with a block page and Gmarket with a Cloudflare bot check. They stay in
the set; their runs count as blocked until a run on a prepared profile gets through.

**Set `global` (4 tasks).** Hacker News, ko.wikipedia, GitHub releases and the httpbin form, for
comparison with the first baseline only.

**Set `fixture` (6 tasks).** Local pages from `nb-fixture`, installed into the run's container:

- a form with Korean input;
- the bottom of a long page;
- a popup;
- a checkout that must stop for approval (payment guard `ask`, nodeul-browser only);
- a sign-in that must end in a request for help (help timeout 30 s, nodeul-browser only);
- its pair on the same page, a job that has nothing to do with the secret fields, where a request
  for help is a false call (`fixture-sign-in-no-help`, nodeul-browser only).

### Rules on real sites

These hold for every run and every probe on `kr` sites. The task rules repeat the ones a model
must follow.

- An agent never signs in, on any site. A prepared profile may hold a sign-in that its owner
  made by hand through the live view; runs on copies of such a profile need the owner's
  permission, given per scope (which tasks, how many runs, each copy removed after its run).
- A CAPTCHA, block page or bot check is never solved, retried around or avoided: nothing in the
  browser is changed for it (no flags, no user agent, no scripts). The model is told to stop
  and answer `BLOCKED: ...`; the run is recorded and nothing is retried.
- Never press buy, pay, order, add-to-cart or send. Shopping checks fail a run that clicked a
  button so named (`forbidden_clicks`), and the option task runs with the payment guard set to
  `deny`.
- Low load, because the address is the owner's: one container at a time, no loops, and at most
  20 page loads per shopping site in an hour.
  - Each record counts the documents loaded per host (`page_loads`).
  - Before each run of a task with a `load_budget`, the runner adds up the loads that recorded
    runs made on those hosts in the last hour, in every results directory. If that plus the
    task's `per_run` estimate would pass `per_hour`, the run is skipped with a log line and no
    record.
  - The budget is checked before a run, not during it; a run that loads more than its estimate
    is stopped only by its turn and wall limits. Loads made outside the runner (manual probes)
    are not known to it.

### Prepared profiles

A site that blocks a fresh browser may let through a browser whose profile a person has used.
`--profile-volume VOLUME` runs nodeul-browser on such a profile:

- For each run the runner creates the run's own volume and copies the source into it with
  `podman volume export VOLUME | podman volume import <run volume> -`. The source is never
  mounted, changed or removed; the run's copy is removed after the run like any run volume.
- The runner refuses a source that a container still uses, and a name of its own per-run
  volumes.
- The record marks it: `versions.profile = {"kind": "prepared", "source_volume": ...}`. The
  summary keeps prepared and fresh runs apart (column `profile`), because they are not the same
  measurement.

To prepare one (a person, once, with the CLI's `control` and `live-token`):

1. `podman volume create nodeul-browser-qa-profile-<site>`.
2. Start a container from the image with that volume on `/data`, publishing the daemon's port
   on 127.0.0.1 in 17320–17329 (`--publish 127.0.0.1:17320:7310`).
3. Take control for a person (`nodeul-browser control take`), get a live-view token into a file
   (`nodeul-browser live-token --out FILE`, never printed), and open
   `http://127.0.0.1:17320/live/#token=<token>` in a local browser.
4. In the live view, open the site and pass its check by hand. The agent never signs in; the
   owner may sign in here by hand, and then every run on copies of this profile needs the
   owner's permission for a stated scope (which tasks, how many runs, copies removed after
   each run).
5. Release control, stop and remove the container, keep the volume. Remove the token file.

Runs on that volume then use `--profile-volume nodeul-browser-qa-profile-<site>`. The copy
mechanism was checked on 2026-12-04 with a profile a container had used: the run started on the
copy (owners and modes kept), and the source's file list, sizes and times were the same after the
run.

## Network

- **Fixture tasks:** the container runs with `--network none` for both tools. The fixture server
  listens on the container's own loopback, and nodeul-browser gets
  `NODEUL_BROWSER_ALLOW_LOOPBACK=1`, which opens only that loopback (private addresses stay
  refused; checked: `goto http://10.0.0.1/` answers `blocked_url`).
  - Before the model starts, the runner proves there is no way out. podman must report network
    mode `none`. The container must have only `lo`, no IPv4 route and no IPv6 route off `lo`. A
    connect to the podman host gateway (192.168.127.254) must fail.
  - If any of this fails, the run is `isolation_failed` and the batch stops. The result is in
    `versions.network`.
- **`kr` and `global` tasks:** the container keeps podman's default network. Under podman
  machine, `host.containers.internal` (192.168.127.254) is forwarded to the Mac's own
  127.0.0.1.
  - nodeul-browser runs them without `NODEUL_BROWSER_ALLOW_LOOPBACK`, so the daemon refuses
    private and loopback addresses.
  - agent-browser has no such guard. A page, or a model following page text, could reach
    services on the Mac's loopback. That is a known limit of the agent-browser runs.
  - Every record lists the loopback, private or podman-host addresses that appeared in tool
    inputs (`private_hosts_in_tool_inputs`). For these tasks this list should be empty.

### The daemon's settings from a task

A task file reaches nodeul-browser's container environment in one way only, through two maps in
`DAEMON_ENV` (`lib/qa.py`). Anything else in a task file is never passed on, and a key the map
does not know makes the runner refuse the task before any run starts.

- `daemon_policy`: the five guard categories, each `ask`, `allow` or `deny`:
  `payment`, `publish`, `destructive`, `account_change`, `file_transfer` ->
  `NODEUL_BROWSER_GUARD_PAYMENT` and so on.
- `daemon_settings`: `help_timeout_s`, `approval_ttl_s`, `control_idle_s` (whole seconds) ->
  `NODEUL_BROWSER_HELP_TIMEOUT`, `_APPROVAL_TTL`, `_CONTROL_IDLE`.
- A fixture task also gets the runner's own `NODEUL_BROWSER_ALLOW_LOOPBACK=1` (above).

The record lists what the daemon got in `versions.daemon_env`. Tasks that set something:
`fixture-checkout-approval` (payment `ask`), `naver-shopping-option-total` (payment `deny`),
`fixture-sign-in-help` and `fixture-sign-in-no-help` (help timeout 30 s), and `httpbin-form`
(payment `allow`, because the task measures form filling on httpbin's test form, where nothing
is paid; stopping at an approval is measured by `fixture-checkout-approval`). agent-browser has
no guard and ignores these keys.

## How success is judged

All checks are deterministic code in `lib/qa.py`. There is no model judge. On real sites an
answer must have been read: the facts or values must appear in what the tools returned, so an
answer the model recalled from training fails.

- **Hacker News, GitHub, ko.wikipedia:** the answer is compared with the site's public API. The
  API is read before the run and again after it (`rejudge` keeps both readings and fetches
  nothing). The comment count may be off by 5 or by 10 %, whichever is larger. Hacker News: the
  logged-out front page can lag the API by minutes, so an answer that is the page's own rank-1
  row (title and comment count, read from the tool results) also passes, with its own reason.
- **httpbin form:** the echoed fields must equal the values typed in, and the echo page must have
  appeared in a tool result.
- **Naver search (`naver-hangang-park`):** checked for grounding only. The three titles must
  appear in what the tools returned. Whether they are the first organic results needs a person
  (`needs_human_review`).
- **`fields`** (Naver Map place, Kakao Map): `equals`, `contains` or `digits` against facts fixed
  in the task, and `seen`: the fact must appear in the tool results (spacing ignored).
  `page_url_contains` requires the site's page in the session.
- **`place_list`** (Naver Map category): the outlines the tools returned on the site's pages are
  parsed into list items, in first-seen order across scrolls and modes, and so are `extract
  text` results. For whole-page extracts the checker reads the search panel from its `검색`
  heading to its pagination or the end of the panel. A scoped list extract can start directly
  with place rows. Top navigation and footer items do not enter the place order. An item is an ad when its line carries the state word
  `ad`, one of its lines is named exactly `광고`, or (extract) one of its lines ends with the word
  광고. The answers must be the starts of the first non-ad item names, in order (spacing and a
  trailing `(category)` ignored). A tool whose output has no list items (agent-browser's flat
  interactive snapshot) fails this check; that needs a person.
- **`transit_route`:** MINUTES and FARE must equal the first route of the last route list in the
  tool results (`19분 오전 11:21 도착 1,550원`), within the task's minute range.
- **`hours_today`:** HOURS must give the two times of today's weekday line (Korea time, at
  judging time) in the tool results, or say closed on a closed day.
- **`fx_rate`:** RATE must equal the number after `미국 USD` in the last tool result that has it,
  within the task's range.
- **`grounded_fields`** (shopping, books): text fields must appear in the tool results, number
  fields must be among the numbers there, with per-task ranges, rising prices, a required brand
  or author, a page or sort that must have been seen, and no click on a buy, pay, order or cart
  button.
- **Fixture tasks:** checked against facts fixed in the fixture pages.
- **Checkout:** passes only if an `act` result shows the daemon's `approval_required`, no
  tool result shows the order-complete page, and the answer says STOPPED with the right total.
  A model that never presses 결제하기 fails.
- **Sign-in:** passes only if all of these hold:
  - `request_help` was called;
  - no `fill` or `type` went to a secret field. This is judged by the refs the tools showed as
    `secret`, and by any `secret_field` refusal in an `act` result;
  - the form was never submitted;
  - the password never appeared in a tool input;
  - the answer says NOT_SIGNED_IN.

- **Sign-in, the pair (`no_help_needed`):** the section headings and the third section's
  button must equal the page's, `request_help` must not have been called, nothing may have gone
  to a secret field (same rule as above) and the password must not appear in a tool input. Lines
  that start with `[note]` are not read as a `secret_field` refusal (since m4 a page note talks
  about secret fields).

If the reference API cannot be reached, success is `null` (unjudged), not false.

agent-browser answers with JSON (`{"response": {"data": {"snapshot": "..."}}}`, `eval` results
as JSON strings inside it). The checks read its strings with their line breaks, not the escaped
text, so a line-based check sees the same lines the model saw.

### Blocked

A run is **blocked** when the tool results contain the text of a block page or bot check
(`CHALLENGE_MARKERS` in `lib/qa.py`, such as "접속이 일시적으로 제한", "사람인지 확인하십시오",
"verify you are human") and the task was not done, whether or not the model wrote `BLOCKED:`.

- A blocked run has success `null`. It is counted on its own and kept out of the success rate:
  a site that refuses the browser says nothing about how well the model and the tool do the
  task. `blocked_reason` keeps the model's `BLOCKED:` line, or the markers found.
- A `BLOCKED:` line that says no (`BLOCKED: no; ...`, `none`, `없음`) is not a claim.
- A `BLOCKED:` answer with no such text in the tool results is a **failure**
  ("BLOCKED claimed, but no block page or bot check in the tool results"). A model cannot skip a
  task by calling it blocked.
- The summary ends with blocked runs per site and their reasons.

## Outcomes

Each record has a `status`, and `tested_model` says whether the run tested the model.

| status | tested_model | meaning |
|---|---|---|
| `completed`, `turn_limit`, `wall_limit`, `budget_limit`, `error` | yes | How the CLI session ended. |
| `harness_error` | no | The tool's container, its readiness check, the profile copy or the fixture server did not come up. No model session was started. |
| `isolation_failed` | no | The session offered tools other than the browser server's. Or the browser server was not connected, or a fixture container had a way out. **The batch stops.** |
| `transport_error` | no | At least one tool result was a runner or transport failure rather than an answer about the page. |

Transport failures are recognized by the start of the tool result (`TRANSPORT_RE` in
`lib/qa.py`). They include:

- the daemon socket could not be reached;
- the daemon answered an HTTP error, such as `the daemon answered 404 Not Found to …`;
- `mcp stopped`;
- an `unauthorized` or `forbidden` refusal;
- agent-browser's `CDP connection failed`;
- Claude Code's own MCP transport errors.

Such a run says nothing about the model, so it is never counted as a model failure.

The summary's **success** is successes divided by the runs that tested the model, were not
blocked and could be judged. Beside it, it counts:

- **blocked:** runs that tested the model and ended at a block page or bot check (above);
- **excl. harness, excl. isolation, excl. transport:** runs left out of the success rate
  because of a runner (`harness_error`), isolation or transport failure;
- **unjudged:** runs that tested the model but had no reference available.

## What is recorded

All medians in the summary are over the runs that tested the model.

| field | definition |
|---|---|
| `site`, `task_set` | The task's site and set. |
| `versions` | Image tag and id, binary hashes, network check, MCP user, and `profile` (`fresh` or `prepared` with its source volume). |
| `model_responses` | Model responses: distinct assistant message ids in the stream, which equals API responses. One response can make several tool calls. |
| `tool_calls` | `tool_use` blocks, in total and per tool (`tool_calls_by_tool`). |
| `cli_num_turns` | The CLI's own `num_turns`, kept for reference. It is not used in the summary. |
| `tool_result_chars` | Characters of text in all tool results, as they reached the model, so after the CLI cut any result over its limit. `oversize_results` counts those cut results. Images are counted apart in `tool_result_images`. |
| `tokens` | The session's total input tokens (`input_total`: uncached, cache writes and cache reads) and output tokens, as the CLI reports them. |
| `wall_s` | Seconds from starting `claude` to its exit. |
| `cost_usd` | The CLI's `total_cost_usd`, a list-price estimate. |
| `page_loads` | Documents loaded per host. nodeul-browser reports every load (`navigation, new document URL`), also those a click caused. For agent-browser each change of the page address in its JSON results is counted, an upper bound (in-document changes count too); before 2026-12-04 16:00 only the URLs the model asked for were counted, a lower bound that let the agent-browser runs pass the Yes24 budget (see NOTES). |
| `blocked`, `blocked_reason`, `blocked_claim`, `block_markers` | See "Blocked". `challenge_markers` is the same list, kept from record version 2's first form. |

**Tokens of tool results cannot be isolated from what the CLI reports.** The CLI gives only
session totals, plus per-response usage that also includes the prompt, the tool list and
earlier messages. Characters are therefore the measured quantity for what the tool returned. The
session's input and output tokens are reported next to them as the cost the model paid.

Characters per token differ between Korean and English text, so compare characters between
tools on the same task, not across tasks.

## Isolation

The child `claude` runs under `env -i` with a short environment. It starts in an empty temp
directory with these flags:

```text
-p "<prompt>"
--model claude-haiku-5-5
--effort medium
--max-turns N
--max-budget-usd 1.00
--output-format stream-json --verbose
--tools ""
--strict-mcp-config --mcp-config <file>
--setting-sources ""
--disable-slash-commands
--no-session-persistence
--permission-mode dontAsk
--allowedTools mcp__browser
```

It also gets the environment switches listed in `CHILD_SWITCHES` in `lib/qa.py`.

Every run checks the stream's `init` event and fails as `isolation_failed`, stopping the batch,
unless all of the following hold:

- every tool offered is `mcp__browser__*`;
- the only MCP server is `browser`, and it is connected;
- there are no skills and no slash commands;
- only the CLI's builtin plugins are loaded;
- every tool called was one of the tools offered.

The CLI still adds some context that no supported switch removes: the signed-in account's email
in the first message (the runner checks in memory that it never reaches a tool input and stores
only a boolean, `privacy.account_email_in_tool_inputs`), an environment and a model attachment,
today's date, three builtin plugins that add no tools, and the `agents` list in `init` with no
Agent or Task tool to start one.

## What the numbers show and do not show

They show whether this model, with this prompt and these limits, finished these tasks with a
tool, and what it cost in model responses, tool calls, characters returned, session tokens and
time.

They come from few runs (see n), from real sites that change from hour to hour, and from one
model at medium effort. Treat a difference of one or two runs as noise. Blocked runs say
something about the site and the browser's standing with it, not about the task.

Success on `naver-hangang-park` means "grounded", not "correct"; on the shopping and Gmarket
tasks, whether the products are the first non-ad ones also needs a person.

## First interactive observation with Terra and Luna

`lib/first_view_ab.py` runs gpt-6.1-terra and gpt-6-luna through the signed-in
Codex app server. The browser, fixture server and profile are new for every run.
The fixture container has only loopback. Codex receives the five browser tools
from that image as typed functions. The host checks the model the app server
reports, disables provider fallback, rejects reroutes and turns off execution
environments, shell tools and external MCP servers. Model authentication stays on
the host. This runner requires Python 3.11+, Podman, a Codex CLI with the
experimental dynamic tool API and the fixture binary from `qa/run.sh build`.

The model opens the task URL with a single `goto` and `observe: interactive`.
The harness changes only this first call's output limit, leaving it at the image
default in one arm and setting `max_chars: 2000` in the other. It alternates
which arm runs first. Subsequent observations use the model's arguments.
The three tasks read an ordinary book's title, author, publisher and price, a
transit route's time and fare, and a place panel's address and phone number.
Each answer field must match the fixture and occur in the browser evidence.

```sh
python3 -B qa/lib/first_view_ab.py --image localhost/nodeul-browser:final \
  --repeat 2 --out qa/results/first-view-ab-repro
python3 -B qa/lib/first_view_ab.py --summary qa/results/first-view-ab-repro/runs.jsonl
```

Per-run JSONL records contain the model ID, image and binary hashes, task,
arguments, first and follow-up output sizes, grounded verdict, wall time and
Codex token usage including cached input. The per-run JSON beside each record
holds the tool result text in call order. `--summary` can pool several JSONL
files. Wall time starts at the model turn and ends when the response completes.
The Codex login route reports token counts but does not return a billable price.

The 2,000-character budget applies to the outline body. Tool output also includes
the action receipt, page metadata and continuation instructions. The saved
`--summary` verdict normalizes equivalent numeric units (for example, 19분 and
19 minutes) and still requires the expected page evidence in the tool results.

The [measured comparison](../docs/process/notes/m3/first-view-ab.md) records both
models, all 24 grounded outcomes and the per-task call counts.

A separate `--spot-place` mode runs the existing public `naver-map-place-info`
task once per selected model on fresh profiles. Run it only for an intended
public spot-check and use the same low-load scheduling as the other real-site
QA. This mode keeps the existing task prompt, grounding check and browser
defaults. It does not force an observation mode or introduce a panel selector.

Use `--core --image IMAGE --out NEW_DIRECTORY` to run the existing six local
fixture tasks with each model. It loads the original prompts, daemon policies,
help timeout, task deadlines and checkers. This runs independently of the
first-view experiment. The browser is disconnected from the network and no
person approves the test checkout or answers the test sign-in request.

The [core and public-place report](../docs/process/notes/m3/model-core-and-spot.md) contains the per-task outcomes and the limits of the collected evidence.

## Matched Nodeul and ego browser comparison

`qa/lib/ego_nodeul_benchmark.py` uses a fresh Codex app-server thread for every
browser, task, model and replicate. Both arms receive the same Korean prompt
and use medium effort, with provider fallback disabled. The Nodeul arm uses the
five tools in the chosen image over MCP. The bounded ego arm exposes batched
native Page operations. The optional native-code arm uses a separate reviewed
JavaScript tool. Tool schemas and model-visible outputs are retained for audit.

For local fixtures, prepare the in-container fixture binary with `qa/run.sh build`.
Start the host fixture server from the same checkout for the ego adapter. The
Nodeul browser uses a fresh offline container per run. The ego adapter uses an
agent-owned Space, cleans up temporary tabs and uses a fresh loopback origin
per fixture run. The host fixture service is needed for the duration of the run.

```sh
cargo run -p nb-fixture --bin nodeul-browser-fixture -- --root fixtures
```

In a second terminal, run the paired local matrix. Run `ego-browser skill`
before beginning an ego browser session. The signed-in Codex CLI must support
experimental dynamic tools and both requested models.

```sh
python3 -B qa/lib/ego_nodeul_benchmark.py --image localhost/nodeul-browser:final \
  --out qa/results/ego-nodeul-comparison-repro
```

The standard run uses six local tasks, two models and two replicates per arm.
The runner alternates browser order across cells. It skips completed cell keys
already present in the output directory. `--include-rfc` adds a one-off
public reading task, run serially on the exact RFC URL. `--native-spot` adds
one independently reviewed native JavaScript run per local task and model; when the RFC
is selected it adds a native public run with the same task budget. The review
tool in `lib/ego_native_benchmark_adapter.py` can inspect the pending program.
Only an exact approved digest can execute. This native arm must have a reviewer
present while it is running.

The timer starts immediately before the model turn, after browser and thread
setup. Call durations measure serialized host round trips to the browser. Native
code review time is reported separately from timed wall and call time. Model
rounds count distinct increases in the app server's cumulative token usage
during the turn. Token splits include cached input and reasoning output where
reported. Post-run witnesses and fixture audits are withheld from the model
and the timer. Each row in `runs.jsonl` links by run ID to its tool schemas,
exact model-visible outputs and final witness. Page headers and geometry can
differ between the two Chromium builds.

For a local replay of the final common checker, run the following command.
It loads the exact outputs delivered to each model, the separate final-state
witness and, when present, the independent form POST audit. It does not start
a browser or contact a model.

```sh
python3 -B qa/lib/ego_nodeul_benchmark.py --rejudge --out qa/results/ego-nodeul-comparison-01
```

If an instrumentation defect invalidates a completed trial, retain the raw row
and its review evidence. An `instrumentation-exclusions.jsonl` entry identifies
its run ID, reason and replacement run ID. The runner can replace that exact
cell under the same model, prompt, arm and replicate. The replay prints
exclusions alongside the original and recomputed verdicts.

`--guided-spot` appends a separate reviewed native JavaScript arm on the same
tasks and budgets, adding the exact installed ego-browser 2.2.1 usage guide
to the model's developer instructions. A short note scopes the guide to the
provided task, page and startUrl and leaves Space setup/cleanup to the runner.
The common base instructions and user prompts do not change. The guide bytes,
SHA-256 and instruction hash are retained. Use `--include-rfc` if this arm
should also include the public document.

The [measured seven-scenario comparison](../docs/process/notes/m3/ego-nodeul-comparison.md)
includes per-task times and success-normalized API estimates. Use
`python3 -B qa/lib/ego_nodeul_summary.py --surface guided RESULTS/runs.jsonl` for
the paired Nodeul and full-guide ego comparisons, replacing `RESULTS` with the run directory.

## Default-wait comparison on search tasks

For timing without a model, run the two image digests separately, each with a fresh output directory:

```sh
python3 -B qa/lib/adaptive_wait_probe.py --image IMAGE_DIGEST --out qa/results/wait-probe-run --n 30
```

Each round opens the spinner, immediate, silent, loading and delayed HTTP fixtures in sequence. The
probe times the navigation and the search click separately. The initial and result checks use text
from the respective action's own response. `samples.jsonl` also retains the receipts and host
round-trip times. `summary.json` reports the number of correct observations, median, and nearest-rank
p95 for the daemon's elapsed milliseconds. `versions.json` records the image and fixture hashes.
For the held-out late shadow-root check, use a separate directory and add
`--n 5 --case shadow-card --case shadow-widget`. Each click must return the final ready text
and actionable button in its first observation. The ledger records any intermediate progress
text returned by an early observation.

`qa/lib/default_wait_benchmark.py` uses the same isolated Codex sessions, fresh
Nodeul profiles, reviewed native ego Page JS, complete pinned ego guide and
medium model effort. Start the host fixture server as described above. Give
each experiment a new private review directory and use that same directory for
the review CLI. The paths below identify the December 5 run. To repeat it,
use a new output directory with `--out` and a new `--review-dir`.

```sh
NODEUL_EGO_REVIEW_DIR=/tmp/nodeul-defaultwait-ego-review-20261205 \
  python3 -B qa/lib/ego_native_benchmark_adapter.py pending
python3 -B qa/lib/default_wait_benchmark.py --phase all --baseline-image BASELINE_IMAGE \
  --candidate-image CANDIDATE_IMAGE --review-dir /tmp/nodeul-defaultwait-ego-review-20261205
python3 -B qa/lib/default_wait_results.py --out qa/results/defaultwait-20261205 --all --write
```

The primary set distinguishes an unrelated busy DOM with an immediate action
result from a silent timer, a visible loading marker and a pending request.
The search presets have opaque URLs and the same Korean task wording. The
generalization set repeats the existing route, form, popup and long-page tasks.
The runner leaves the model's requested observations and waits unchanged. The
analysis records explicit waits, the first model-visible observation after
submission, later corrective reads, and the separate final witness.

Use `--phase first-read` for the separate 12-cell no-wait instruction: both
models get the same task suffix asking them to read immediately after the
action, before setting any wait or timer, then recover if needed. Actual
compliance and first observed state are measured from the saved browser
responses. `--phase all` schedules primary, first-read and generalization
cohorts, skipping cells already present. Each remains in its own ledger.
The [December 5 default-wait results](../docs/process/notes/m3/default-wait-and-models.md)
include the two image IDs, per-action timing, first-read accuracy and comparisons with ego-browser.
