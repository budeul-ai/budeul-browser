<div align="center">

<img src="packaging/desktop/icon.svg" alt="" width="80" height="80">

# budeul Browser

**Share a Chromium tab with your AI agent.**

[Download](https://github.com/budeul-ai/budeul-browser/releases) · [Desktop](docs/desktop.md) · [CLI and MCP](docs/agent-guide.md) · [Server](docs/server.md) · [Site plugins](plugins/README.md) · [Official plugins](https://github.com/budeul-ai/budeul-browser-plugins)

</div>

The agent can follow links, fill out forms, and check the result through the CLI or Model Context Protocol (MCP). Take over to sign in, then hand the same tab back.

![An agent comparing three hikes in the Day hikes workspace. Take Control is available beside the address bar.](docs/images/desktop-agent.png)

## Quick start

[Install the app](docs/desktop.md#install) on macOS 13+ (Apple Silicon) or Ubuntu 24.04 (amd64 or arm64). Open it and leave it running. On macOS, add the bundled CLI to your shell.

```sh
export PATH="/Applications/Budeul Browser.app/Contents/MacOS:$PATH"
```

Open a new tab and read its links in the default workspace.

```sh
budeul-browser health --ready
budeul-browser act tab new https://example.com
budeul-browser extract links
```

For **Codex or Claude Code**, run `budeul-browser skill install` once. In a new chat, try “Use budeul-browser to tell me where the first link on this page leads.”

For an **MCP client**, choose **Copy MCP Command** in the app to connect over stdio. To connect from another machine, [share one workspace over HTTP](docs/agent-guide.md#share-a-workspace-from-an-ubuntu-vm).

## Install a site plugin

Use a build where `budeul-browser plugin install --help` lists `--package` and `--ref`. Install a [budeul-ai official package](https://github.com/budeul-ai/budeul-browser-plugins) or a plugin from your own Git repository.

```sh
budeul-browser plugin install navermap
budeul-browser plugin install navershopping
budeul-browser plugin install git+ssh://git@git.example.com/team/browser-plugins.git --package erp --ref v1.0.0
budeul-browser plugin list
```

The workspace owner chooses the tools to expose when opening a named workspace. Both CLI and MCP calls use that grant. See [the setup guide](plugins/README.md) and [a private ERP starter](https://github.com/budeul-ai/budeul-browser-plugins/tree/main/examples/erp).

## Profiles and workspaces

A **profile** holds cookies and site data. Use separate profiles for different accounts. Each **workspace** has its own tabs, control, and approvals. One agent can run several workspaces in parallel, even within the same profile.

On a regular profile, the CLI and MCP tools can [inspect requests, console messages, rendering and cookies](docs/agent-guide.md#inspect-performance-network-console-and-cookies). **Cookie changes affect all workspaces in the profile** and can sign the user out. Share access only with trusted clients.

Press **⌘1** on macOS or **Ctrl+1** on Ubuntu. Choose a profile, then a workspace. Switching views leaves the agent’s connection in place.

| All profiles | Workspaces in `work` |
| --- | --- |
| ![Three profiles contain five workspaces. The work profile has one help request.](docs/images/desktop-profiles.png) | ![The agent controls Default, you control Day hikes, and Train tickets needs help.](docs/images/desktop-workspaces.png) |

When [a task needs help](docs/images/desktop-help.png), select **Take Control**. Choose **Return to Agent** when you finish. Only that workspace pauses.

*The screenshots show the [source build](docs/desktop.md#build-from-source). Releases through v0.1.2 use the earlier overview.*

## Connect an agent

Use one MCP connection per workspace. Read the page with `snapshot`, locate elements with `find`, interact with `act`, and collect results with `extract`. Call `request_help` when someone needs to step in.

| Goal | Guide |
| --- | --- |
| Resume a conversation or run several in parallel | [Bind a workspace to a thread](docs/agent-guide.md#one-workspace-per-conversation) |
| Click by name, inspect a screenshot, or transfer files | [Browser tools](docs/agent-guide.md#browser-tools) |
| Connect StoneTread to a desktop session | [StoneTread example](docs/agent-guide.md#stonetread) |
| Run Chromium in a container or Pod | [Server setup and live view](docs/server.md) |

## Development

[Build the desktop app](docs/desktop.md#build-from-source) or [run a local server](docs/server.md#run-locally) with [development tokens](docs/server.md#development-tokens). Run `scripts/check.sh` for static checks and unit tests, then `scripts/e2e.sh` for Chromium integration tests.

[Architecture](docs/architecture.md) · [Design](docs/design.md) · [QA](qa/README.md) · [Development notes](docs/process/README.md) · [Contributor instructions](AGENTS.md)

## License

`UNLICENSED`. See [third-party notices](docs/server.md#third-party-notices).
