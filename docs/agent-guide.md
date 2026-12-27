<a href="../README.md"><img src="../packaging/desktop/icon.svg" alt="budeul Browser home" width="36" height="36"></a>

# CLI and MCP

[Desktop setup](desktop.md) · [Browser tools](#browser-tools) · [Remote desktop access](#share-a-workspace-from-an-ubuntu-vm) · [Server connections](server.md#connect-an-agent)

## Codex and Claude Code

The desktop package includes the CLI. With version 0.1.1 or later on your `PATH`, run `budeul-browser skill install`. Start a new conversation and select `$budeul-browser` in Codex or `/budeul-browser` in Claude Code.

| Command | Result |
| --- | --- |
| `budeul-browser skill` | Print the guide bundled with your CLI version. |
| `budeul-browser skill install --target codex` | Install for Codex only. Use `--target claude` for Claude Code. |
| `budeul-browser skill status` | Show paths and installation status. |
| `budeul-browser skill uninstall` | Remove only unchanged copies of the bundled skill. |

The default install writes [SKILL.md](../skills/budeul-browser/SKILL.md) under both `~/.agents/skills/budeul-browser/` and `~/.claude/skills/budeul-browser/`. With v0.2.1 or later, run `budeul-browser skill install` again to update an unchanged v0.1.1, v0.1.2 or v0.2.0 launcher marked `outdated`. The installer preserves custom files and links. Browser data, shell configuration, and MCP connections stay untouched.

## One workspace per conversation

Start the desktop app and create a `work` profile. Run these commands as the same OS user. A stable thread ID lets a platform recover the same workspace after a retry or human handoff.

```sh
ws=$(budeul-browser --profile work workspace ensure --thread-id trip-42 --name "Trip planning") &&
  budeul-browser --profile work workspace open "$ws" &&
  budeul-browser --profile work --workspace "$ws" snapshot
```

`ensure` registers a workspace once and prints its ID. Use `--json` for the registration details. Leave `--workspace` and `BUDEUL_BROWSER_WORKSPACE` unset for `ensure`. Only `open` starts the session.

To choose IDs yourself, register each workspace once with `create`. IDs start with a lowercase letter or digit and use 1–40 lowercase letters, digits, hyphens, or underscores. The optional `--thread-id` associates an existing conversation with the new workspace.

```sh
budeul-browser --profile work workspace create hikes --name "Day hikes" --thread-id trip-1
budeul-browser --profile work workspace create trains --name "Train tickets" --thread-id trip-2
budeul-browser --profile work workspace open hikes
budeul-browser --profile work workspace open trains
budeul-browser --profile work workspace list
```

Run separate conversations in parallel. Actions within a workspace run in sequence. A human takeover, an approval request, or closing one workspace leaves the others running.

```sh
budeul-browser --profile work workspace close hikes
budeul-browser --profile work --workspace trains snapshot
```

The CLI resolves each ID from its flag, then `BUDEUL_BROWSER_PROFILE` or `BUDEUL_BROWSER_WORKSPACE`, then `default`. Tools fail if the target is missing or closed. Changing the visible tab in another workspace leaves this target unchanged.

## Delete closed workspaces and profiles

Only the owner should manage storage. Leave `--workspace` and `BUDEUL_BROWSER_WORKSPACE` unset. These commands preview the exact targets without deleting them.

```sh
budeul-browser profile list
budeul-browser --profile work workspace delete hikes
budeul-browser --profile work workspace delete-closed
budeul-browser profile delete work
```

Review the profile, IDs and count. Repeat the same command with `--confirm <preview-value>` to commit. The CLI also accepts `--yes` to review and commit the current set in one invocation. Use `--json` for `profile`, `workspaces`, `count`, `deleted` and the preview's `confirm`. An empty bulk selection is safe. If the selection changed, review again.

- Workspace deletion removes the thread mapping, journal, traces and private downloads. It preserves the profile's login and other conversations. Close a named workspace first. Bulk deletion skips open and default workspaces. Removed IDs stay reserved in this profile to keep stale clients from reaching a different conversation. Use `ensure` again to get a fresh ID.
- Profile deletion removes **all** sign-ins, site data and workspaces for that desktop profile. Close it first. The built-in `default` profile and a server's deployment volume are protected. A multi-workspace server supports the workspace commands with `--run-dir /run/budeul-browser` instead of `--profile work`.

For a trusted local owner client, start a separate, explicitly scoped stdio MCP process.

```sh
budeul-browser --profile work mcp --management
# Or on a multi-workspace server, under the daemon owner's account
budeul-browser --run-dir /run/budeul-browser mcp --management
```

It exposes `workspace_list`, `workspace_delete` (requires `workspace`), `workspace_delete_closed` and, for a named desktop profile, `profile_delete`. For example, call `workspace_delete` with `{"workspace":"hikes"}`, show the owner the selected items, and only after approval repeat with the returned `confirm` field. The confirmation binds the review to the selected data. It does not authenticate a caller. Never attach this management connection to a web automation agent. Normal stdio and HTTP MCP connections retain their workspace scope.

## MCP identity

The server name is `budeul-browser` over both stdio and HTTP. Clients can display **budeul Browser** and a 32×32 PNG from `serverInfo` during initialization (2025-11-25) or discovery (2026-07-28). The icon travels as a data URI and requires no network request.

## Connect over stdio

Choose **Copy MCP Command** in the app, or configure the client to launch the command for an open workspace.

```sh
budeul-browser --profile work --workspace trains mcp
```

Each MCP connection has one fixed target. Clients on the same workspace share tabs, control, and approval policy. An `agent_instance_id` belongs to one desktop profile. A host can give one agent separate, authorized connections to workspaces in different profiles. See the [parallel StoneTread tests](../qa/stonetread/README.md).

A process with unrestricted shell access as the desktop owner can also reach management sockets. For a tools-only client, expose just its `agent.sock` or provide a dedicated HTTP MCP endpoint and tool token. Keep control sockets and control tokens private.

## Site plugins

An owner can [install packages from Git](../plugins/README.md) for a company site. Read the [ERP starter](https://github.com/budeul-ai/budeul-browser-plugins/tree/main/examples/erp) and adapt the origin and controls before publishing. Use one named workspace per conversation. This example assumes a signed-in `company` profile and the package ID `acme-erp`.

```sh
budeul-browser plugin install git+ssh://git@git.example.com/platform/tools.git --package erp --ref v1.0.0
ws=$(budeul-browser --profile company workspace ensure --thread-id orders-7)
budeul-browser --profile company workspace open "$ws"
budeul-browser --profile company --workspace "$ws" plugin tools
budeul-browser --profile company --workspace "$ws" --json plugin run acme_erp_search_orders --args '{"query":"Kim"}'
budeul-browser --profile company --workspace "$ws" mcp
```

New regular workspaces include all enabled plugins. Installation keeps existing conversations unchanged. Choose `--plugins acme-erp`, specific tools with `--tools`, or `--tools none` only to restrict the new workspace. The CLI, stdio and HTTP MCP use the same grant. Use separate profiles for different accounts. Only the owner manages packages. Treat page output as untrusted data.

## Browser tools

Naver Map and Shopping use the current profile just like [other plugins](../plugins/README.md). Search first. Use an `item_id` from that workspace for a detail query. Stop on login, a block or a mismatch. A separate visitor profile is optional for anonymous, tool-only access.

On regular profiles, MCP, the CLI, and the server’s `POST /v1/tools/<name>` API share five built-in tools by default. The host manages workspace creation and permissions separately.

| MCP tool | Use | CLI example |
| --- | --- | --- |
| `snapshot` | Read the page structure and current element references. | `budeul-browser snapshot --mode interactive` |
| `find` | Locate matches across frames and beyond the viewport. | `budeul-browser find "Save trail" --role button` |
| `act` | Run 1–20 ordered steps and read the resulting page. | `budeul-browser act click e7` |
| `extract` | Read text, links, tables, forms, or downloads. | `budeul-browser extract links` |
| `request_help` | Give a person time to complete a step in the same tab. | `budeul-browser request-help sign_in "Please sign in."` |

### Target an element

To inspect the first document before late content arrives, use `budeul-browser act --until-load goto "$url"` or `budeul-browser act --until-load tab new "$url"`. MCP accepts `"until":{"load":true}` after either navigation. Use the default wait for dynamic content or specify the expected text or control when you know it.

When several panels have the same button, limit the search to a panel from your current snapshot. For example, `budeul-browser find '저장' --role button --ref e59` searches only e59 and its descendants. MCP accepts `{"text":"저장","role":"button","ref":"e59"}`. If a match has `ref_role`, its ref points to the containing element, such as a combobox that owns the matching option.

Use the latest reference from `snapshot` or a unique role and accessible name. For example, on the [sample trail page](images/desktop-agent.png), first check whether saving requires approval, then act if authorized.

```sh
budeul-browser preflight click --role button --name "Save trail"
budeul-browser act --until-text "Saved" click --role button --name "Save trail"
budeul-browser extract text --max-chars 4000
```

Place `--tab` and `--until-text` before the action. The actions `click`, `fill`, `select`, `check`, `uncheck`, and `hover` accept `--role` and `--name` after the action. Names match exactly, including case, after whitespace normalization. On `not_found` or `ambiguous_target`, inspect a fresh snapshot and use a verified reference.

The equivalent MCP `act` arguments for the click are below.

```json
{"steps":[{"do":"click","role":"button","name":"Save trail"}],"until":{"text":"Saved"}}
```

If the expected label also appears in instructions, wait for the control itself. The condition requires one enabled, drawn control with that exact role and name, including offscreen controls. It checks the outline. The subsequent action still verifies the target, hit point and approvals.

```sh
budeul-browser act --until-role button --until-name '상세 보기' click --role button --name '목록 열기'
budeul-browser act wait --role button --name '상세 보기'
```

Use the first command to act once and wait. Use the second on its own if the page is already changing. In MCP, use `"until":{"role":"button","name":"상세 보기"}` or a step like `{"do":"wait","role":"button","name":"상세 보기"}`. If the condition matches in a popup, read the reported tab ID before acting there.

On `approval_required`, stop and ask the person to review the pending step. Check the outcome of a timed-out action before considering any retry.

If a submitted page is waiting for an answer, call `snapshot` on the indicated tab immediately. Each read has a limit. If the first read still shows the waiting note, read that tab once more. Confirm the result on the new page. If both reads are still waiting, report that confirmation is pending. Never submit again to obtain a receipt.

### Screenshots and files

Visual snapshots are opt-in. MCP clients must pass the JPEG image block to the model. Use the returned snapshot ID and CSS pixels measured from the top left of the viewport. Refresh the snapshot after each page change. Replace sample IDs and coordinates with current values.

```sh
budeul-browser snapshot --visual --save view.jpg
budeul-browser act pointer s42 320 180
budeul-browser snapshot --visual --save next.jpg
budeul-browser act pointer s44 80 120 260 140
```

The second pointer example drags within one canvas. Some sensitive pages, verification screens, and documents a person has edited block visual access.

**Only select authorized files.** The page can read a file as soon as you select it. Uploads accept one regular file up to 512 KiB, subject to the request body limit. Stop if file transfer needs approval. List completed downloads to get a file ID and save files up to 8 MiB to a new path.

```sh
budeul-browser act upload --role button --name "File input" ./sample.txt
budeul-browser extract downloads
budeul-browser extract downloads --file-id "$id" --save out.csv
```

| MCP tool | Example arguments |
| --- | --- |
| `snapshot` | `{"visual":true}` |
| `act` | `{"steps":[{"do":"pointer","snapshot_id":"s42","x":320,"y":180}]}` |
| `act` | `{"steps":[{"do":"upload","ref":"e7","filename":"sample.txt","content_base64":"dGVzdA=="}]}` |
| `extract` | `{"what":"downloads"}` |
| `extract` | `{"what":"downloads","file_id":"<64-character ID from the list>"}` |

The list contains up to 100 recent downloads for the workspace. Anyone with its tool token can access permitted downloads. MCP returns file bytes in a Base64 resource block. Keep `--json` output containing attachments out of logs.

### Inspect performance, network, console and cookies

Regular profiles support these operations over stdio MCP, HTTP MCP and the CLI. They use the existing `act` and `extract` tools. They do not require a separate development profile or an open DevTools port. Give this access only to a trusted client. Public-search profiles remain limited to their assigned site tools.

| Tool | Arguments | Result |
| --- | --- | --- |
| `extract` | `{"what":"performance"}` | Navigation and paint timing, up to five long animation frames and 20 slow resources from this document. |
| `act` | `{"steps":[{"do":"diagnostics","op":"start"}]}` | Start a fresh recording for the current web tab and its top-level origin. |
| `act` | `{"steps":[{"do":"diagnostics","op":"reload_no_cache"}]}` | Reload once without the HTTP cache. The usual POST protection applies. |
| `act` | `{"steps":[{"do":"diagnostics","op":"reload_slow","latency_ms":400}]}` | Reload once without the HTTP cache under a minimum same-origin network latency. |
| `extract` | `{"what":"requests"}` | HTTP status and failure, redirects, pending work, duration, response timing, transfer size and cache information as available. |
| `extract` | `{"what":"console"}` | Warnings, errors and uncaught exceptions from the top document, with available locations and repeat counts. |
| `act` | `{"steps":[{"do":"diagnostics","op":"clear"}]}` | Discard recorded events and continue collecting. |
| `act` | `{"steps":[{"do":"diagnostics","op":"stop"}]}` | Discard recorded events and stop. |
| `extract` | `{"what":"cookies"}` | Names, domains, paths, expiry, size, partitioning and security flags of cookies applicable to the top-level URL. Values are omitted. |

Pass `tab` to choose a tab in the connected workspace. For example, `{"tab":"t2","what":"requests","max_chars":4000}` returns one page. Continue with `offset` while the list is stable. A navigation within the same origin keeps the recording. Use `start_verbose` in place of `start` only if you need log, info and debug messages from a trusted site. The tab retains at most 256 requests and 100 console groups in memory. Recording ends on stop, origin change, handoff, pause, tab closure, restart or the one-hour limit. Page timings can include activity before recording started. Unavailable durations are omitted. Connection and TLS times overlap.

The CLI also accepts `budeul-browser act diagnostics start`, `start_verbose`, `clear`, `stop` and `reload_no_cache`. Request and console offsets such as `+125ms` use the same clock from the beginning of recording or the last clear. A request with `from=#3` follows a redirect from request 3. Each recording starts its own sequence. Compare `wait` (end of send to first response headers), `headers` (request start to end of headers) and `download` (remaining time to completion). These intervals overlap. A pending request's total is its age so far.

To test latency on a safe page, measure `reload_no_cache` first. Read `performance`, run `budeul-browser act diagnostics reload_slow 400` and read `performance` again. To verify recovery, repeat the normal uncached reload and measure it. Check the navigation type to distinguish the initial visit from a reload. If you started recording before the test, compare each `response_end` with the matching document's `total` in `requests`. Different Chromium versions can report the simulated delay before the first byte or during download. The note in the output describes the current document's load history. The optional `latency_ms` is a minimum response delay of 1–2,000 ms (default 200). The actual request may already take longer. The [Chrome network rule](https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-emulateNetworkConditionsByRule) only targets requests to the current origin in this tab during the reload step. Concurrent requests in the tab can be affected. The rule is removed when the step ends, including on cancellation. Recording stays off unless you start it. Both reload modes refuse POST resubmission. Avoid reloading pages with unsaved work.

Read `performance` after each diagnostic reload. For consecutive reloads of the exact same URL in this tab, the **diagnostic reloads** line shows up to five measured `response_end` values in order. A regular visit stays outside this sequence. Each number belongs to one reload, even if you read it twice. `normal` means `reload_no_cache` and `slow` means `reload_slow`. A skipped or unavailable reading is `unmeasured`. The configured delay can differ from the measured value.

You can compare reloads with network and console recording off. Changing the URL, a regular navigation or reload, a handoff, or starting, clearing or stopping recording resets the sequence. Use `act diagnostics stop` to discard the sequence even when recording is off.

For a slow interaction, inspect `performance` again after the screen updates. For 300ms after tab activity, a performance read on a visible page allows up to 120ms for Chromium to report a long frame. Frame timestamps start at document navigation. The browser's [Long Animation Frames API](https://developer.chrome.com/docs/web-platform/long-animation-frames) supplies the observed frame duration, input blocking time, render duration and the longest attributed script with its forced style and layout time when available. Intervals can overlap. The buffer can be incomplete, especially in a background tab. Neither a zero count nor an unsupported metric rules out a stall.

Cookie edits affect the profile's shared cookie jar. They can sign the user out or change behavior in another conversation. Verify intent, tab, exact origin including any non-default port, and scope first. The daemon serializes tool edits across the profile. A second delete returns `not_found`. A site can still change cookies independently. The following examples are for a disposable site already open on `https://demo.example`.

```json
{"steps":[{"do":"cookie","op":"set","origin":"https://demo.example","name":"theme","value":"dark","path":"/","secure":true,"same_site":"Lax","max_age_s":3600}]}
```

```json
{"steps":[{"do":"cookie","op":"delete","origin":"https://demo.example","name":"theme","path":"/"}]}
```

A successful `cookie set` confirms that a matching name, domain and path exist. It leaves the stored value unread. If asked to verify one non-sensitive site preference directly, read it after setting it and before the next action. Use `extract` with `{"what":"cookies","origin":"https://demo.example","cookie_name":"theme"}` or `budeul-browser extract cookies --cookie-name theme --origin https://demo.example`. Check any requested page effect separately.

The exact origin and a unique matching name are required. Only simple page-readable settings are shown. Names must include a preference component such as `theme`, `lang`, `locale`, `layout`, `density`, `currency`, `timezone`, `color`, `variant` or `consent`. Values are limited to short letters, digits, hyphens and underscores. HttpOnly, partitioned and credential-like values stay hidden. Never request secrets. Filtering cannot identify every private string.

Cookie setting accepts a cookie-safe ASCII value. Enter a canonical origin without a trailing slash. An existing cookie retains unspecified attributes. Supply the exact domain and path if names overlap. A new cookie defaults to host-only, path `/`, session lifetime and Secure on HTTPS. `same_site` accepts `Lax`, `Strict` or `None`. Do not weaken an existing `secure` or `http_only` flag. Partitioned cookies are listed but cannot be edited through an ambiguous partition. Verify the result in `extract` and on the page before retrying.

Never put real credentials or session values into an MCP call, shell history or a chat. The model provider can retain tool input. The recorder excludes headers, bodies, URL credentials, query strings and fragments. External resource URLs show only the origin. Treat messages, names and paths as untrusted, potentially sensitive site data even after filtering. Keep raw transcripts private.

### Resume after help

Keep the `request_help` call connected while the person works. On `handed_back`, read the same tab again. Stop on timeout or automatic return.

On a server with [sign-in from the conversation](server.md#sign-in-from-the-conversation), `request_help` answers `pending` at once with a `request_id`, whatever the reason. End your turn, or ask again with that ID. The answer comes when something changes or after 20 seconds.

```sh
budeul-browser request-help --status help-9c1f22ab-3
```

The equivalent MCP arguments are `{"request_id": "help-9c1f22ab-3"}`. On `handed_back`, take a new snapshot and check the page. After a sign-in, `site` says only whether the login page is gone. On `declined`, `nobody_came`, or `left_idle`, stop and tell the user. Do not start another request by yourself, and never ask for the password in the conversation.

If the person explicitly says they have finished and asks to continue, the local desktop owner can also reclaim control in that workspace.

```sh
budeul-browser --profile work --workspace trains control reclaim &&
  budeul-browser --profile work --workspace trains snapshot
```

Reclaim leaves agent control unchanged if the agent already has it. It rejects a pending help request, a paused session, or a session change during handoff. Remote MCP and tools-only sockets cannot reclaim control.

## Share a workspace from an Ubuntu VM

Desktop sessions use local Unix sockets by default. Start the desktop app on the VM and keep it running. As its OS user, create a profile and workspace once. Skip the creation commands for existing targets. If the target is already open, finish its work and close it before enabling sharing.

```sh
desktop=/usr/lib/budeul-browser/budeul-browser-desktop
"$desktop" create agent --agent-instance-id travel-assistant
budeul-browser --profile agent workspace create booking --name "Train times" --thread-id trip-42
```

Create a private token file and open only the selected workspace.

```sh
key=$(mktemp /tmp/budeul-browser-mcp.XXXXXXXX) &&
  openssl rand -hex 32 > "$key" &&
  budeul-browser --profile agent workspace open booking --mcp-port 7310 --mcp-token-file "$key"
budeul-browser --profile agent --workspace booking snapshot
```

Use a distinct port and token per shared workspace. The token file must have an absolute path, be a private regular file owned by the caller, and contain at least 32 printable, non-space ASCII characters in at most 4,096 bytes. Transfer the token through the agent host’s secret store.

On the agent host, replace `user@vm` with your SSH destination. Keep this tunnel open.

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:17310:127.0.0.1:7310 user@vm
```

Connect a **Streamable HTTP** client to `http://127.0.0.1:17310/mcp` with `Authorization: Bearer <agent-token>`. The VM exposes only the authenticated MCP route on loopback. The token grants tools for `agent/booking`, including permitted visual snapshots and downloads. Management, approvals, and control stay local.

### StoneTread

Set `BROWSER_MCP_TOKEN_FILE` on the agent host to the path of the transferred secret. Add `browser` to your agent’s `toolsets`.

```python
import os
from pathlib import Path

from stonetread.mcp import McpToolset

token_file = Path(os.environ["BROWSER_MCP_TOKEN_FILE"])
browser = McpToolset(
    "browser",
    "http://127.0.0.1:17310/mcp",
    account="agent-booking",
    credentials=lambda request: token_file.read_text().strip(),
    timeout=900,
)
```

`account` identifies the StoneTread connection. The VM binds the workspace when it opens the port. Allow enough time for a person to respond to `browser__request_help`.

To stop sharing, run `budeul-browser --profile agent workspace close booking` on the VM. Close the tunnel and discard the temporary secrets on both hosts. The daemon reads the token once at startup, so deleting the file alone leaves the connection active.

## Shell completion and output

CLI v0.1.2 and later support completion for Bash, Zsh, and Fish. Add the line for your shell to its startup file. In Zsh, initialize `compinit` first.

```zsh
# Zsh, after compinit
source <(budeul-browser completion zsh)
```

```bash
# Bash
eval "$(budeul-browser completion bash)"
```

```fish
# Fish
budeul-browser completion fish | source
```

Press Tab after `--profile` for local IDs or after `--profile work workspace open` for workspace IDs. Use `budeul-browser state` for a control and tab summary, or `budeul-browser --json state` for structured data. The default `--color auto` disables styling in pipes, files, dumb terminals, and when `NO_COLOR` is nonempty. Use `--color never` for plain text or `--color always` for a color-aware pager.
