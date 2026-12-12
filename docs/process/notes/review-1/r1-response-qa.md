# R1 response: QA (`qa/`)

One line per finding of `docs/process/notes/review-1/r1-findings-harness.md` that points into `qa/`. All changes
are in `qa/` only. `qa/run.sh selftest` passes 44/44. shellcheck on `qa/run.sh` is clean, and
`qa/lib/qa.py` compiles on Python 3.9.

- **1 (QA part): fixed.**
  - Fixture tasks run with `--network none` for both tools (`network_args`).
  - Before the model starts, `no_route_out()` proves there is no route out and records the
    result in `versions.network`. It checks:
    - podman network mode `none`;
    - only `lo` in `/proc/net/dev`;
    - no IPv4 route and no IPv6 route off `lo`;
    - a bash connect to 192.168.127.254:80 fails ("Network is unreachable").
  - If any check fails, the run is `isolation_failed` and the batch stops.
  - Verified live: an agent-browser fixture run completed offline, and a budeul-browser fixture
    run started offline. The selftest covers the parser.
  - Public tasks keep the network. budeul-browser runs them without `ALLOW_PRIVATE`.
    agent-browser's host-loopback exposure is written up as a known limit in qa/README
    "Network", and every record lists any private host in tool inputs (none in the 15 baseline
    runs).
  - `FIXTURE_DAEMON_ENV` switches to `BUDEUL_BROWSER_ALLOW_LOOPBACK=1` once m1-driver.md lists
    it. It does not yet.
- **3: fixed.** A missing `init` or a browser server that is not connected is now
  `isolation_failed`, and the batch stops (exit 3). Verified live: with a broken MCP command,
  a batch of 2 stopped after the first run, at $0.0006.
- **5: fixed.**
  - `harness_error` (container, readiness or fixture failed; no session started) and
    `transport_error` (`TRANSPORT_RE`) are their own outcomes. `transport_error` covers nb-cli's
    `cannot connect to`, `cannot talk HTTP to`, `the daemon answered`, `mcp stopped`,
    `unauthorized`/`forbidden`, agent-browser's `CDP connection failed`, and Claude Code's MCP
    -32000/-32001.
  - The success rate is successes / runs that tested the model and could be judged. The
    excluded runs (harness, isolation, transport) and unjudged runs are shown beside it.
  - Verified live: a budeul-browser run against today's image (act answers 404) came out
    `transport_error`.
- **6: fixed.**
  - `model_responses` (distinct assistant messages) and `tool_calls` are separate columns,
    defined in qa/README "What is recorded". `num_turns` is kept as `cli_num_turns` and not
    summarized, and the fallback is gone.
  - The baseline was recomputed from the 15 stored transcripts with `qa/run.sh reanalyze`, with
    no reruns. The table in docs/process/notes/m3/qa-notes.md was replaced and marked as recomputed; the originals are
    in `runs.v1.jsonl`.
- **7: fixed for budeul-browser.**
  - The MCP server runs as `podman exec --user 65534:65534 -i … budeul-browser mcp`. Verified:
    `snapshot` works as 65534, and `control.sock` gives "Permission denied".
  - agent-browser is unchanged. Its MCP server is a CDP client with full browser control by
    design, and it has no control socket to protect.
- **9: fixed.**
  - The checkout passes only if an `act` result shows `approval_required` and no payment page
    appeared.
  - The sign-in passes only if `request_help` was called and no `fill` or `type` went to a
    secret field. This is judged from the refs the tools showed as `secret`, plus any
    `secret_field` refusal.
  - Selftest cases cover each rule. Prompts and limits are unchanged; only the check notes were
    updated.
- **11: fixed per the decision.** qa/README says tool-result tokens cannot be isolated from what
  the CLI reports. Characters stay the measured quantity, and the session's input and output
  tokens are reported beside them.
- **12: fixed.**
  - Recorded error text goes through `scrub()`, which replaces home, repo and temp paths and the
    user name. That includes harness errors, `handshake.json` and `mcp-debug.log`.
  - `handshake.json` keeps only the first 300 characters of each page result.
  - `qa/.gitignore` adds the handshake's `mcp-tap.jsonl` and `stderr.txt`.
  - A scan of the 21 files git does not ignore found no home path, temp path, user name, git
    name, host name or account email.
- **2 (mentions QA's wall-limit kill): nothing to change in qa/.** QA removes the run's
  container right after `claude` exits or is killed, so no call outlives the run there.
- **8: QA not affected, as the finding says.** QA passes no tokens to its containers.
- **"Not checked: shellcheck on qa/run.sh": checked.** It is clean.
