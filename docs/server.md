<a href="../README.md"><img src="../packaging/desktop/icon.svg" alt="budeul Browser home" width="36" height="36"></a>

# Linux server

[Overview](../README.md) · [Agent tools](agent-guide.md#browser-tools) · [Desktop app](desktop.md)

Run one container per agent instance and login environment. The Rust daemon starts Chromium, Xvnc, and Openbox. It talks to Chromium over a private pipe. Persist `/data` to retain the profile, downloads, journal, and traces.

| Mode | Browser sessions | Human access |
| --- | --- | --- |
| Default | One workspace | Watch or take over through [live view](#live-view). |
| `BUDEUL_BROWSER_MULTI_WORKSPACE=1` | Multiple conversations share one Chromium process and sign-in. | Manage control per workspace. People can [sign in from the conversation](#sign-in-from-the-conversation). Full-display live view and raw CDP access are disabled. |

## Enable a company plugin

Start a multi-workspace server with a regular profile. As the daemon owner inside the container, run the following with a repository you trust. Use a read-only deploy credential and a previously verified SSH host key. Keep those credentials separate from browser profiles and agent tokens.

```sh
budeul-browser plugin install git+ssh://git@git.example.com/team/tools.git --package erp --ref v1.0.0
ws=$(budeul-browser --run-dir /run/budeul-browser workspace ensure --thread-id orders-7)
budeul-browser --run-dir /run/budeul-browser workspace open "$ws"
budeul-browser --run-dir /run/budeul-browser --workspace "$ws" plugin run acme_erp_get_order --args '{"order_id":"ORD-77"}'
```

For private IPv4 or IPv6 unique-local destinations, set `BUDEUL_BROWSER_INTRANET_ORIGINS` to exact comma-separated HTTPS origins before starting the daemon. Only origins also declared by a granted authenticated plugin are enabled in that workspace, including for its basic tools, until the workspace closes. Use dedicated profiles, TLS trust and explicit firewall rules. The default Kubernetes policy still blocks private networks. See [plugin permissions and public profiles](../plugins/README.md).

## Run locally

Use Podman, curl, OpenSSL, and the [pinned Rust toolchain](../rust-toolchain.toml). From the repository root, build and start the development container. The start script replaces any existing `budeul-browser-dev` container and reuses its data volume.

```sh
scripts/image.sh
scripts/run.sh
curl -fsS --retry 30 --retry-delay 1 --retry-all-errors http://127.0.0.1:17310/readyz
podman exec --user 65534:65534 budeul-browser-dev budeul-browser snapshot
```

`scripts/image.sh` builds static binaries for the Podman host and packages them as `localhost/budeul-browser:dev`. To build only the Linux amd64 binaries, run `scripts/build.sh --amd64`.

### Use a release image

The [release packages](https://github.com/budeul-ai/budeul-browser/releases) include standalone CLI archives for macOS arm64 and Linux amd64 and arm64. The Linux archives also include the daemon.

For a prebuilt container, sign in to GHCR with package read access. The image tag omits the leading `v`. Both Linux architectures use the same tag. For example, to start version 0.2.1 from a checkout, run the following in place of the build and start commands above.

```sh
version=0.2.1
image="ghcr.io/budeul-ai/budeul-browser:$version"
podman pull "$image"
podman tag "$image" "localhost/budeul-browser:$version"
BUDEUL_BROWSER_IMAGE_TAG="$version" scripts/run.sh
```

### Development tokens

`scripts/run.sh` creates a private, Git-ignored `.dev-tokens.env` file with mode `0600`. The daemon reads the tokens from Podman secrets. For an older file, keep its values and use the keys `BUDEUL_BROWSER_AGENT_TOKEN` and `BUDEUL_BROWSER_CONTROL_TOKEN`. The two values must differ and each must be at least 32 bytes without whitespace.

Only the owner should perform management operations. For example, read server information without putting the control token on the command line.

```sh
sed -n 's/^BUDEUL_BROWSER_CONTROL_TOKEN=/Authorization: Bearer /p' .dev-tokens.env |
  curl -fsS -H @- http://127.0.0.1:17310/v1/info
```

Run `scripts/run.sh --stop` to remove the development container and its Podman secrets. The data volume and `.dev-tokens.env` remain.

## Connect an agent

For **stdio MCP** in the default container, run the agent-side CLI as UID and GID `65534`. That user can access `agent.sock` for browser tools. The daemon owner retains access to `control.sock` and secret files. A host-side client such as Claude Code can use this `.mcp.json` configuration.

```json
{
  "mcpServers": {
    "browser": {
      "command": "podman",
      "args": ["exec", "-i", "--user", "65534:65534", "budeul-browser-dev", "budeul-browser", "mcp"]
    }
  }
}
```

For **Streamable HTTP**, use `http://127.0.0.1:17310/mcp` locally or `http://<browser-service>:7310/mcp` inside a trusted network. Set `Authorization: Bearer <agent-token>` from the client’s secret store. Give agents only the tool token. Restrict network access and terminate TLS at the network boundary.

The [Kubernetes example](../deploy/k8s) uses `http://browser-a1.budeul-browser.svc:7310/mcp` from the allowed namespace. Calls to `tools/list` expose the [five browser tools](agent-guide.md#browser-tools). Calls to `tools/call` use the same tabs as the CLI for that workspace.

A regular workspace tool connection can [inspect network timing and change cookies](agent-guide.md#inspect-performance-network-console-and-cookies). Cookie edits affect all workspaces sharing that profile. Only share regular workspaces with trusted clients. Use separate profiles for different trust boundaries.

## Live view

On a Mac connected to the default development container, run `scripts/live.sh` for a controller link or `scripts/live.sh viewer` for a read-only view. The script opens your default browser with a one-hour token. Use **Take control** to sign in and **Hand back** to resume the agent. While you control the tab, agent tools return `human_in_control`.

To issue a shorter-lived link manually, save the token to a private file in the container. Use the token as the URL fragment in `/live/#token=<live-token>`. Keep the link private.

```sh
podman exec budeul-browser-dev budeul-browser live-token controller --label owner --ttl 600 --out /tmp/live
podman exec budeul-browser-dev budeul-browser state
```

To end access early, pass the numeric ID printed at issuance to `podman exec budeul-browser-dev budeul-browser live-token revoke <ID>`.

## Run conversations in parallel

Set `BUDEUL_BROWSER_MULTI_WORKSPACE=1` in the container environment at startup. Run the following inside the container as the daemon owner. Each thread keeps its workspace ID across retries.

```sh
root=/run/budeul-browser
a=$(budeul-browser --run-dir "$root" workspace ensure --thread-id room-1 --name "Day hikes")
b=$(budeul-browser --run-dir "$root" workspace ensure --thread-id room-2 --name "Train tickets")
budeul-browser --run-dir "$root" workspace open "$a"
budeul-browser --run-dir "$root" workspace open "$b"
budeul-browser --run-dir "$root" --workspace "$a" snapshot
budeul-browser --run-dir "$root" --workspace "$b" snapshot
budeul-browser --run-dir "$root" workspace list
```

Each workspace has its own tabs, action order, approvals, control, and records. Element references are local to the workspace. Closing one ends only its tabs and sharing. After a server restart, registrations persist and named workspaces must be reopened.

To preview cleanup as the daemon owner, use `budeul-browser --run-dir "$root" workspace delete "$a"` after closing that workspace, or `budeul-browser --run-dir "$root" workspace delete-closed` for all closed named workspaces. Only a confirmed request deletes data. The default workspace, active sessions and shared login are retained. [Owner CLI and separate management MCP](agent-guide.md#delete-closed-workspaces-and-profiles)

Keep the run directory and management sockets private to the owner. For external access, supply a distinct `--mcp-port` and `--mcp-token-file` when opening each named workspace. Its authenticated `/mcp` listener uses the IP from `BUDEUL_BROWSER_LISTEN`. Publish only the required ports and give each agent its assigned endpoint and token.

## Sign in from the conversation

A multi-workspace server has no live view. Turn on the input area so that a person can sign in to a website, or do what only a person may, without leaving the chat. Both happen in an iframe that the chat app shows. The agent receives a request ID and the outcome.

- **On a sign-in page you registered**, the person gets fields. The password is encrypted on their device, decrypted only in the daemon, and typed once into the page.
- **Anywhere else**, such as a CAPTCHA, a payment check, or a sign-in no rule knows, the person sees the tab itself and clicks and types in it until they give it back. They see only the tab of their conversation. A sign-in that meets a CAPTCHA goes on this way in the same iframe.

Set all four variables. With only some of them, or without `BUDEUL_BROWSER_MULTI_WORKSPACE=1`, the daemon exits and names the problem.

| Variable | Value |
| --- | --- |
| `BUDEUL_BROWSER_INPUT_LISTEN` | A listener of its own, such as `0.0.0.0:7311` |
| `BUDEUL_BROWSER_INPUT_URL` | The HTTPS origin people reach it at. Use one host per server, different from the chat app’s. |
| `BUDEUL_BROWSER_INPUT_PARENTS` | Origins of the chat apps that may embed it, separated by commas |
| `BUDEUL_BROWSER_INPUT_RULES` | Absolute path of the sign-in rules |

**Register the sites yourself.** Each rule gives the exact address of a sign-in page and the elements that take the name, the password, and the click. Optional entries describe a numeric code, a wait for approval on a phone, and the signs of a CAPTCHA. On a page that matches no rule, the person gets the tab itself. The daemon reads the file again at each request, so a changed rule needs no restart. Start from these [sample rules](../qa/secure-input/rules/sites.json), and deploy only the sites where an account owner has [tried a real sign-in](../qa/secure-input/README.md#실제-사이트에서-확인하기).

**Connect the chat app.** Its server holds the control token and calls port 7310.

1. Subscribe to `GET /v1/events`. On `input_changed`, read `GET /v1/input/requests`. Each entry has the `thread_id` of its conversation, and `view` when the person gets the tab itself.
2. Show a card only to the owner of that browser profile.
3. When the authenticated owner opens the card, call `POST /v1/input/requests/{id}/ticket` with `{"user": "<display name>", "parent_origin": "<chat origin>"}`. The agent later sees this name as the person who helped.
4. Load the returned `url` in an iframe. When it posts `{"type": "budeul-input", "event": "ready"}`, send `{"type": "budeul-input", "ticket": "…"}` to that origin. Set the iframe height from its `height` events, and give it the width of the window while they say `"wide": true`. Never put the ticket in a URL, a log, or the conversation.
5. When the request leaves the list, resume the agent.

The [sample host](../qa/secure-input/host.mjs) and its [page](../qa/secure-input/chat.html) do all of this in two short files. Do not turn the input area on for an app that does not authenticate its users.

**End TLS in front of it.** Route only `/input/v1/` of its host to the input listener, and keep port 7310 private. Whoever can serve another page on this host can read what people type, so restrict who may change its route and certificate. The proxy can also see the pictures of the tab. The [Kubernetes example](../deploy/k8s/agents/a1/input/kustomization.yaml) has the port, the network policy, and the Ingress. It has not run on a cluster.

Every conversation of the profile shares the resulting sign-in. Passkeys, HTTP authentication, permission prompts, and file choosers do not work in the tab view. Typing there is encrypted like the password, but the picture of the tab is protected only by TLS, and the daemon does not clear what a person typed into the site directly. Websites can tell that the browser is automated and may refuse, even after a person passes their CAPTCHA. See the [contract](design.md#89-보안-입력) and its [limits](secure-input-proposal.md#10-지키는-것과-한계).

## Test and release

- `scripts/check.sh` runs formatting, linting, unit tests, dependency checks, and offline Kubernetes checks.
- `scripts/e2e.sh` builds and tests Chromium in disposable containers. `qa/server-workspaces/run.sh` exercises [parallel workspaces](../qa/server-workspaces/README.md) on a local image. `qa/secure-input/run.sh` signs in [from a conversation](../qa/secure-input/README.md), through the input area, to a test site.
- `qa/run.sh eval` evaluates agent tasks. `qa/run.sh bench` measures latency without a model. See the [QA guide](../qa/README.md) for prerequisites.
- [CI](../.github/workflows/ci.yml) selects Linux checks for pull requests and verifies affected Mac builds after merge. The [release workflow](../.github/workflows/release.yml) checks all platforms on manual runs and release tags. A matching `vMAJOR.MINOR.PATCH` tag publishes the archives, checksums, and container images after verification.

## Third-party notices

Desktop packages include the Electron license and Chromium third-party notices. The server image redistributes Debian packages under their individual licenses. The viewer includes noVNC (MPL-2.0). The input area includes [@hpke/core](../crates/nb-input/vendor/README.md) (MIT). The [seccomp profiles](../deploy/k8s/seccomp) derive from containers-common (Apache-2.0).
