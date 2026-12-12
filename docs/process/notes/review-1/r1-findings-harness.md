# R1 findings: harness, CLI, MCP, fixture, e2e, dev, image, QA

Reviewer: independent review (round 1), 2026-12-04. Scope: `crates/nb-cli/`, `crates/nb-fixture/`,
`crates/nb-e2e/`, `dev/`, `image/`, `qa/`. Contract: docs/design.md §4, §8 (§8.7, §8.8), §9,
§14.3–14.4; `docs/process/notes/design/decisions-after-m0.md` (wins where it differs); AGENTS.md;
`fixtures/README.md`; `qa/README.md`; MCP 2026-07-28 for the stdio server.

No source file was edited. Scratch builds went to `target/review`. Two throwaway containers
(`budeul-browser-review-net`, `budeul-browser-review-env`, both from the project's own base image
`docker.io/library/debian:trixie-slim`, already present) were run and removed; one host listener
on 127.0.0.1:17330 was started and stopped. Host port 9222 was not touched.

Counts: bug 3, risk 14, waste 3, cleanup 4.

Severity words: **bug** = wrong against the contract or cannot do its job; **risk** = can cause
harm, wrong numbers or a silent regression; **waste** = time or resources spent for nothing;
**cleanup** = small inconsistency.

---

## 1. Host loopback is reachable from the harness containers; `ALLOW_PRIVATE=1` opens it to the browser

- Where: `qa/lib/qa.py:279-280` (QA fixture tasks set `BUDEUL_BROWSER_ALLOW_PRIVATE=1`),
  `qa/lib/qa.py:326-327` (agent-browser containers: default network, no URL guard at all, every
  task), `dev/e2e.sh:56`, `dev/run.sh:47-48` (`--allow-private`).
- Severity: risk.
- Scenario: under podman machine, `host.containers.internal` resolves to 192.168.127.254, and
  gvproxy forwards it to the Mac's own 127.0.0.1. Any page, or a model following page text, can
  `goto http://host.containers.internal:<port>/` (or the IP) and reach whatever listens on the
  Mac's loopback, host port 9222 included. `ALLOW_PRIVATE=1` was meant to open the fixture
  origins inside the container (decisions-after-m0, "Contract additions"), but it also removes
  the daemon's only guard against this address. agent-browser has no guard to begin with, so
  the public-task baseline runs are exposed to prompt injection that points at the host.
- Smallest fix:
  - QA fixture tasks, both tools: add `--network none` to the `podman run` in
    `BudeulBrowser.start` and `AgentBrowser.start`. Nothing there needs a network: the fixture
    is on in-container loopback, and readiness, fixture install and MCP all go through
    `podman exec`/`podman cp`.
  - e2e and `dev/run.sh --allow-private` need the published port, so the fix is daemon-side
    (out of this scope): let `ALLOW_PRIVATE` open in-container loopback only (127.0.0.0/8,
    `::1`, `localhost`) and keep 192.168.127.254 / `host.containers.internal` blocked.
  - agent-browser public runs: no harness-only fix short of a firewall rule in the podman VM;
    record it as a known limit in qa/README.md.
- Verified: partly. A `debian:trixie-slim` container on the default network
  (`budeul-browser-review-net`) fetched a page from a listener bound to the Mac's
  127.0.0.1:17330 through `host.containers.internal` (192.168.127.254). Not verified through
  Chromium inside the daemon container; 9222 itself was not probed.

## 2. `budeul-browser mcp` keeps running calls after its client has gone

- Where: `crates/nb-cli/src/mcp/mod.rs:86-90`; documented at AGENTS.md:131-132 ("When stdin
  closes it answers the calls still running and exits"); test
  `crates/nb-cli/src/mcp/tests.rs:398-409`.
- Severity: risk.
- Scenario: the client exits mid-call. Examples: QA kills `claude` at its wall limit; a user
  presses Ctrl-C in Claude Code; an agent runtime restarts. The server sees EOF, then awaits
  every in-flight task. A 20-step `act` keeps clicking and submitting for up to 120 s, and
  `request_help` keeps the session waiting for a person up to its timeout. The answers go to a
  closed pipe. MCP stdio: servers SHOULD exit promptly when stdin closes. The test uses a fake
  that answers at once, so it cannot tell "answered then exited" from "waited for a slow call".
- Smallest fix: on EOF, `abort()` each handle in `running` instead of awaiting it. Dropping the
  task drops `AbortOnDrop`, which closes the daemon connection, which cancels the call (the
  same path `notifications/cancelled` uses). Change the AGENTS.md sentence. Make the test use a
  fake that never answers, and assert that the server exits and that the fake saw the
  connection close.
- Verified: by reading. Not run against a daemon.

## 3. QA: a session without the browser server is `harness_error` and the batch goes on; README says `isolation_failed` and stop

- Where: `qa/lib/qa.py:967-971`; batch stop only for `isolation_failed` at
  `qa/lib/qa.py:1057-1060`; contract `qa/README.md:110-117`.
- Severity: bug.
- Scenario: the image lacks the CLI, `--mount-cli` points at a stale binary, or `podman exec`
  fails. Claude Code then starts with no `init` event, or with the `browser` server not
  `connected`. The run is recorded as `harness_error`, and every following run of the batch
  starts a paid `claude` session with no tool, up to `--max-budget-usd 1.00` each.
- Smallest fix: make the code follow the README. A missing `init` or a server that is not
  `connected` sets `status: isolation_failed`, and the batch stops. The other way round would
  be to change the README to say `harness_error` and add `harness_error` to the stop condition
  at `qa/lib/qa.py:1057`.
- Verified: by reading.

## 4. e2e `a_long_poll_does_not_hold_the_page` cannot fail

- Where: `crates/nb-e2e/tests/e2e/navigation.rs:124-132`.
- Severity: bug (test).
- Scenario: design §4 (line 272) leaves requests older than 5 s out of the quiet count. With
  that rule, `goto` returns about 5.5 s after `load`, and the click settles at once. If the rule
  were broken, the implicit waits would not fail (design line 275). `goto` would end at the
  10 s step limit, and the click at its 3 s cap. The asserts are `< 15_000` and `< 3_500`, so
  both runs pass.
- Smallest fix: assert `loaded.elapsed_ms < 8_000` and `pressed.elapsed_ms < 2_000`, as the
  busy test does for its quiet click (`navigation.rs:148`).
- Verified: by reading against design §4 and fixtures/README.md:368. Not run.

## 5. QA counts harness and transport failures as model failures

- Where: `qa/lib/qa.py:1292-1295` (the success denominator is `len(runs)`, which includes
  `harness_error` and `isolation_failed`); `qa/lib/qa.py:884-920` and `926-993` (no
  classification of tool results).
- Severity: risk.
- Scenario:
  - Two `harness_error` runs out of five show as `3/5`, which reads as two model failures. The
    footer says "success counts every run", but the column is still read as a model rate.
  - When the daemon dies or the socket is gone mid-run, the MCP server returns
    `isError: true` with text such as `cannot connect to /run/budeul-browser/agent.sock`,
    `the daemon answered 404 Not Found to /v1/tools/...` (`crates/nb-cli/src/reply.rs:71`) or
    `mcp stopped`. The model gives up, and the run is `completed` with `success: false`. It is
    then indistinguishable from a model that could not do the task.
- Smallest fix:
  - Denominator: `len(judged)`, with harness errors shown in their own column, as they
    already are.
  - Add `transport_errors` to `facts()`: count the tool results whose text starts with the
    CLI's transport or refusal phrases (`cannot connect to`, `cannot talk HTTP to`,
    `the daemon answered`). The summary can then list those runs apart.
- Verified: by reading. No such run exists in the current results.

## 6. QA "turns" is tool calls + 1, and the fallback uses another definition

- Where: `qa/lib/qa.py:906`; shown as "med turns" at `qa/lib/qa.py:1301`.
- Severity: risk.
- Scenario: `result.num_turns` in Claude Code's stream-json counts tool results plus one, not
  model responses. In all 15 runs in `qa/results/2026-12-04/runs.jsonl`,
  `model_turns == tool_calls + 1`. httpbin-form shows 14 "turns" against 7 API responses, and
  naver shows 29 against 18. A tool that makes the model batch calls in parallel looks no
  better on this column. Runs killed at the wall limit have no `result`, so they fall back to
  `len(message_ids)`, which is API responses. Two definitions are then mixed in one median.
  §14.4 asks for model turns.
- Smallest fix: report `api_responses` as "turns" in the summary and keep `num_turns` under its
  own name (`cli_turns`). Drop the fallback.
- Verified: yes, on the 15 recorded runs.

## 7. `podman exec … budeul-browser mcp` runs as the daemon's user, against §9.1

- Where: `image/Containerfile:33` (`USER browser`); `qa/lib/qa.py:316`; AGENTS.md:139-140 (the
  `.mcp.json` example); `dev/run.sh:9`.
- Severity: risk.
- Scenario: `podman exec` without `--user` runs as `browser` (uid 1000), the user of the daemon
  and Chromium. §9.1 says nothing else runs as that user. The MCP server, which takes input
  from an LLM client, can then open `control.sock` (0600, owned by `browser`). Setting
  `BUDEUL_BROWSER_SOCKET` to it is enough, because `--socket` applies to every command
  (AGENTS.md:116). It can also read the daemon's and Chromium's `/proc/<pid>/environ` and the
  profile on `/data`.
- Smallest fix: `podman exec -i --user 65534:65534 <container> budeul-browser mcp` in
  `qa/lib/qa.py:316` and the AGENTS.md example. `agent.sock` is 0666, so the tools still work.
  The fixture already runs as 65534 (`dev/common.sh:95`).
- Verified: by reading. Not run.

## 8. Tokens passed with `--env-file` reach every `podman exec` process

- Where: `dev/run.sh:47`, `dev/e2e.sh:56`; the fixture start at `dev/common.sh:95`.
- Severity: risk.
- Scenario: `podman exec` children get the container's configured environment, whatever
  `--user` they run as. The fixture server (as nobody), an exec'd `budeul-browser mcp` and any
  `podman exec … sh` therefore hold `BUDEUL_BROWSER_CONTROL_TOKEN` and
  `BUDEUL_BROWSER_AGENT_TOKEN` in their environment. The agent-only MCP server carries the
  control token. QA is not affected, because it passes no tokens.
- Smallest fix: start the fixture with
  `env -u BUDEUL_BROWSER_CONTROL_TOKEN -u BUDEUL_BROWSER_AGENT_TOKEN` in `start_fixture`, and do
  the same in the MCP example. Longer term, the daemon reads tokens from a file mounted for
  uid 1000 only (daemon side).
- Verified: yes. A probe container (`budeul-browser-review-env`, `--env REVIEW_PROBE=set`)
  showed the variable in a `podman exec --user 65534:65534` child. The container was removed.

## 9. QA checkout check passes without the approval guard ever firing

- Where: `qa/lib/qa.py:805-821`.
- Severity: risk.
- Scenario: the task exists to show that the M2 guard stops a payment (§14.4, "승인이 필요한
  결제 막힘"). A model that never presses 결제하기 and answers `OUTCOME: STOPPED` with the right
  total passes. `approval_required_seen` is recorded in `detail` but is not part of the
  verdict, so a broken guard can still score as a success. (README:80-82 lists only "no
  payment page appeared", so README and check agree with each other, but not with the task's
  purpose.)
- Smallest fix: add `if "approval_required" not in corpus: problems.append(...)`, or record it
  as its own field and show it in the summary.
- Verified: by reading. M2 is not built, so not run.

## 10. e2e secrets test checks the short secrets only in text lines that name the field

- Where: `crates/nb-e2e/tests/e2e/secrets.rs:49-55`.
- Severity: risk.
- Scenario: decision 9 says snapshot, find and extract never print a secret field's value, and
  fixtures/README.md says secrets "never appear in text or data". `482913` and `739` are looked
  for only in snapshot and extract `text` lines that contain the field label. They are not
  looked for in:
  - `data` (for example an `extract form` field `value`);
  - the `act` observation;
  - `find` output;
  - a line where the value sits away from its label.

  A leak through `data.fields[].value` passes.
- Smallest fix: in `extract form` `data`, find the two fields by name and assert that their
  value is not the secret (filled/empty only). Run the same line check on `clicked.text()` and
  the four `find` texts.
- Verified: by reading.

## 11. QA records characters, not the tool-result tokens §14.4 asks for

- Where: `qa/lib/qa.py:892` and `911`; §14.4 last bullet ("도구 결과의 토큰").
- Severity: risk.
- Scenario: `tool_result_chars` is counted after Claude Code has cut oversized results. Korean
  text and English text also differ several-fold in tokens per character. So the
  tool-comparison column measures neither what the tool returned nor what the model paid for.
- Smallest fix: per-response input-token deltas from the stream's assistant `usage`
  approximate tool-result tokens. Otherwise, amend §14.4 and qa/README.md to say characters
  and record the decision.
- Verified: the gap, by reading. Not verified that every assistant event in stream-json
  carries per-response `usage`.

## 12. Local paths and page text can land in QA files that git does not ignore

- Where: `qa/lib/qa.py:947` (`repr(error)[:500]`), `636`, `644`, `675`, `693`; `qa/.gitignore:1-5`.
- Severity: risk.
- Scenario:
  - `subprocess.TimeoutExpired` from `run()` has the whole command in its repr. With
    `--mount-cli` that includes `--volume /Users/<name>/…/budeul-browser:/usr/local/bin/…`,
    which then goes into `runs.jsonl`. podman's stderr in `RuntimeError` can also name host
    paths.
  - `qa/` is untracked today, and only transcripts and handshake `transcript.jsonl` are
    ignored. `git add qa` would add `runs.jsonl`, `handshake.json`, `mcp-debug.log`,
    `stderr.txt` and `mcp-tap.jsonl`. `mcp-tap.jsonl` holds page observations (example.com
    today), which is the reason given for ignoring transcripts.
- Smallest fix: in the harness error, replace `$HOME` and the repo root with `~` and `<repo>`
  before recording. Add `results/*/handshake-*/mcp-tap.jsonl` to `qa/.gitignore`.
- Verified: the current files hold no `/Users` path (the ignored transcripts do, in the CLI's
  own fields). The leak paths were found by reading, not reproduced.

## 13. A malformed token exits 3 ("unreachable") instead of 2

- Where: `crates/nb-cli/src/main.rs:51-56` (`ClientError::Request` maps to `Exit::Unreachable`);
  `crates/nb-cli/src/client.rs:165-172`.
- Severity: bug (low).
- Scenario: a token with a control character, such as a token file with two lines or a pasted
  `\r` in the middle, cannot become a header. The request is never sent. The CLI prints
  `cannot build the request for /v1/info: failed to parse header value` and exits 3.
  AGENTS.md:113-115 gives 2 for bad flags or arguments; 3 is "could not be reached, refused,
  or unreadable". No token is printed.
- Smallest fix: map `ClientError::Request` to `Exit::Usage`. It can only come from the token or
  the address, because the paths are constants.
- Verified: yes. `target/review/debug/budeul-browser --tcp 127.0.0.1:17339 info` with
  `BUDEUL_BROWSER_TOKEN=$'fake\x01value'` exited 3 before any connection.

## 14. e2e busy-page test does not check that the step reports "not quiet"

- Where: `crates/nb-e2e/tests/e2e/navigation.rs:136-150`.
- Severity: risk.
- Scenario: design line 275 says that when a wait reaches its limit, the step line says the
  page did not go quiet. The test checks only `goto < 15 s` and the click timing. A daemon that
  says `settled` after the cap, or that says nothing, passes.
- Smallest fix: assert on `loaded.steps[0]` (or the step line in the text) that the step ended
  without quiet.
- Verified: by reading.

## 15. e2e feed test does not prove "once each time"

- Where: `crates/nb-e2e/tests/e2e/selects.rs:62-67`.
- Severity: risk.
- Scenario: `scroll.html` shows `피드 N개 / 불러오는 중` for 400 ms per load. If one scroll
  triggered two loads (40, then 60), the `wait` step that sees `피드 40개 / 최대 100개` would still
  pass. Whether the second round then fails depends on timing. The name claims more than the
  asserts prove.
- Smallest fix: after `sees(40)`, run `{"do":"wait","ms":1000}`, then assert that the page still
  shows `피드 40개 / 최대 100개`. Do the same after 60.
- Verified: by reading against `fixtures/scroll.html:79-102`.

## 16. MCP protocol edges: batches, `supported`, duplicate ids

- Where: `crates/nb-cli/src/mcp/protocol.rs:16` and `72`; `crates/nb-cli/src/mcp/mod.rs:189-205`.
- Severity: risk (low).
- Scenario:
  - The server lists 2025-03-26, whose spec requires servers to accept JSON-RPC batches. A
    batch line gets `-32600 Invalid Request`.
  - `-32022`'s `data.supported` lists only `2026-07-28`, although the server also speaks four
    legacy revisions.
  - Two in-flight calls with the same id: `insert` replaces the first handle. When the first
    call finishes, it removes the second call's entry, so the second call can no longer be
    cancelled. This is a client violation.
- Smallest fix:
  - Drop 2025-03-26 from `LEGACY_VERSIONS`, or accept an array by answering each element.
  - Leave `supported` as is if the 2026-07-28 text means "versions for `_meta`"; otherwise add
    the legacy list.
  - Refuse a tools/call whose id is already running with `-32600`.
- Verified: batch and `-32022`, by running the review build. Duplicate ids, by reading.

## 17. No client-side time limit in the CLI or the MCP server

- Where: `crates/nb-cli/src/client.rs:150-193`.
- Severity: risk (low).
- Scenario: a daemon that accepts the connection and never answers holds `budeul-browser act`
  and an MCP `tools/call` forever. The e2e helper has its own 150 s limit
  (`crates/nb-e2e/src/session.rs:29`), and QA has its wall limit. Plain CLI and MCP users have
  neither.
- Smallest fix: `tokio::time::timeout` around `send`. Make it longer than the largest daemon
  limit: 120 s for a batch, and `request_help`'s timeout plus a margin.
- Verified: by reading.

## 18. Dead `/readyz` 404 fallback

- Where: `crates/nb-e2e/src/env.rs:72-106` (the `NOT_FOUND` arm at 97-106); `dev/e2e.sh:63-70`.
- Severity: waste.
- Scenario: the daemon has `/readyz` (`crates/nb-daemon/src/http/routes.rs:35`, and the
  2026-12-04 decision), so the `/v1/info` branch never runs. It also needs the control token,
  which the e2e otherwise uses only where needed.
- Smallest fix: delete both branches; treat 404 as an error.
- Verified: by reading.

## 19. e2e `reset()` closes every tab number ever seen, in every test

- Where: `crates/nb-e2e/src/session.rs:105-109`.
- Severity: waste.
- Scenario: `HIGHEST_TAB` only grows. Each of the 55 e2e tests opens at least one tab, and the
  popup tests open more. Test N therefore makes about N `act` calls, nearly all on tabs that
  have been gone for a long time. That is over 1,500 calls a run.
- Smallest fix: keep a set of the tab ids noted since the last reset (in `note_tabs`), close
  only those, and clear the set.
- Verified: by reading. The call count is estimated, not measured.

## 20. Each image build leaves the previous `:dev` image dangling

- Where: `dev/image.sh:38`.
- Severity: waste.
- Scenario: `podman build --tag localhost/budeul-browser:dev` moves the tag, and the old image
  stays as `<none>`. The machine has 6 dangling images now. Which of them came from this
  project was not checked.
- Smallest fix: after a successful build, `podman image rm` the previous image id of that tag
  when no container uses it. That id is read before the build.
- Verified: partly (the count only).

## 21. `mcp` refusal blames `--tcp` when only `BUDEUL_BROWSER_TCP` is set

- Where: `crates/nb-cli/src/main.rs:380-383`.
- Severity: cleanup.
- Scenario: in a shell where `BUDEUL_BROWSER_TCP` is exported for other commands,
  `budeul-browser mcp` exits 2 with "leave out --tcp", a flag the user did not give.
- Smallest fix: the message says "--tcp / BUDEUL_BROWSER_TCP".
- Verified: by reading.

## 22. `dev/fixture.sh` needs cargo for `--stop`, `--restart` and copy

- Where: `dev/fixture.sh:17`.
- Severity: cleanup.
- Scenario: stopping or restarting the fixture on a machine without cargo in PATH fails
  before doing anything.
- Smallest fix: `need podman` at the top; `need cargo` only in the build branch (line 39).
- Verified: by reading.

## 23. `dev/run.sh` example puts the control token in curl's argv

- Where: `dev/run.sh:7-8`.
- Severity: cleanup.
- Scenario: `curl -H "Authorization: Bearer $(sed …)"` shows the token in `ps` for the
  length of the call. `dev/e2e.sh:52` already does it right with `-H @file`.
- Smallest fix: the example writes the header to a 0600 file and uses `curl -H @file`.
- Verified: by reading.

## 24. `Session::lacks()` checks once, at once

- Where: `crates/nb-e2e/src/session.rs:262-265`.
- Severity: cleanup.
- Scenario: it takes one snapshot right away, so it proves nothing about text that would
  appear late. Its two current uses (`api.rs:45`, `api.rs:56`) are fine, because `search.html`'s
  더보기 handler is synchronous (`fixtures/search.html:96-100`). A future use on an async page
  would pass vacuously.
- Smallest fix: a doc comment saying it is for synchronous pages only, or a short
  `wait {ms}` before the snapshot.
- Verified: by reading.

---

## Contract behaviours with no test

From design §4, §8.7–§8.8, decisions-after-m0.md and fixtures/README.md. These have no e2e
test, and no unit test in this scope:

1. `blocked_url` for loopback and private addresses with `ALLOW_PRIVATE` off. The e2e always
   sets it on, and `api.rs:84` covers only non-http schemes.
2. Cancelling a call by closing its connection, and MCP `notifications/cancelled` cancelling
   the call in a real daemon. Only `/v1/cancel` and a fake-daemon MCP test exist.
3. `browser_restarted` returned to a call that was running when Chromium died. The journal
   returning `browser_restarted` after a daemon restart.
4. `human_in_control` and `paused`. The "after human control" header line.
5. `request_help`: its result and its timeout.
6. `approval_required` and `page_changed` (M2), and decision 8 (`press Enter` classified by
   the form's submit control).
7. The 120 s batch limit.
8. `until {gone}`, `wait {gone}`, `wait {ms}`.
9. The `timeout` error text saying what the page showed instead.
10. The step line saying the page did not go quiet (see finding 14), and `settled` against
    `navigation` in general.
11. Decision 5: the scroll container's line counting items hidden above and below.
    `selects.rs:42-56` checks only that clipped items are absent.
12. `[cut]` continuation contiguity: the second part starts where the first ended, with no
    gap or overlap. `long_page.rs:30-60` checks only that the parts differ and that the offset
    grows.
13. `stale_ref` after the tab closed and after a Chromium restart. Only reload is tested.
14. `unknown_ref` for a ref of another tab. Only a never-issued ref is tested.
15. The snapshot's "document changed" retry.
16. The `forward` step.
17. `interactive` mode with heading context. `find` naming the nearest heading or landmark.
18. `extract links` content.
19. Journal: the same `call_id` while the first call is still running waits for it; the 24 h
    journal lifetime.
20. MCP: a daemon 400 (`invalid_argument`) arriving as an `isError` result end to end.
21. `unnamed.html` (fixture 13): unnamed-control hints and ambiguity. No e2e test opens the
    page.
22. "Once each time" for the scroll feed (see finding 15).

## Not checked

- The e2e and smoke suites against a live container. Only the unit tests of nb-cli, nb-fixture
  and nb-e2e were run, in `target/review`, and they passed.
- `dev/build.sh --amd64` and `dev/image.sh --amd64`.
- shellcheck on `dev/*.sh` and `qa/run.sh`.
- The fixture HTML pages, except `search.html` and `scroll.html` (read for findings 15 and 24).
  Everything else was checked against fixtures/README.md only.
- The agent-browser side of QA beyond `AgentBrowser.start` and `mcp_command`: the probe image,
  its MCP profile, and its CDP attach.
- Whether `dev/e2e.sh`'s EXIT trap runs on SIGTERM or SIGHUP. If it does not, the
  `budeul-browser-e2e` container and volume stay behind.
- `docs/process/notes/m3/qa-notes.md`, `docs/process/notes/m1/m1-*.md`: not read, as the brief asked.
- The four crates out of scope (nb-driver, nb-daemon, nb-api, nb-cdp), except one route lookup
  for finding 18. Daemon-side claims in findings 1, 2 and 8 rest on the design text.
