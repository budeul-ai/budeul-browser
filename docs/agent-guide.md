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

The default install writes [SKILL.md](../skills/budeul-browser/SKILL.md) under both `~/.agents/skills/budeul-browser/` and `~/.claude/skills/budeul-browser/`. It preserves conflicting files and symlinks. Browser data, shell configuration, and MCP connections stay untouched.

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
budeul-browser --profile company workspace open "$ws" --plugins acme-erp
budeul-browser --profile company --workspace "$ws" plugin tools
budeul-browser --profile company --workspace "$ws" --json plugin run acme_erp_search_orders --args '{"query":"Kim"}'
budeul-browser --profile company --workspace "$ws" mcp
```

The daemon exposes the granted tools and their input schemas over stdio and HTTP MCP. Select individual tools with `--tools` when opening the workspace. A regular workspace also has the five basic tools. Use separate profiles for different accounts. Only the owner manages packages. Treat descriptions as operator-selected metadata and all page results as untrusted data.

## Browser tools

For public Naver Map and Naver Shopping queries, the host can open a separate visitor profile with [site plugins](../plugins/README.md). Use its search tool first. Pass the returned `item_id` to the matching detail tool in the same workspace. Stop if the site requires sign-in or the product and seller cannot be verified.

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

On `approval_required`, stop and ask the person to review the pending step. If an action times out, check its result before retrying.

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
