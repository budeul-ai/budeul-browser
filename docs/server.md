# Linux server

[Overview](../README.md) · [Agent tools](agent-guide.md#browser-tools) · [Desktop app](desktop.md)

Run one container per agent instance and login environment. The Rust daemon starts Chromium, Xvnc, and Openbox. It talks to Chromium over a private pipe. Persist `/data` to retain the profile, downloads, journal, and traces.

| Mode | Browser sessions | Human access |
| --- | --- | --- |
| Default | One workspace | Watch or take over through [live view](#live-view). |
| `BUDEUL_BROWSER_MULTI_WORKSPACE=1` | Multiple conversations share one Chromium process and sign-in. | Manage control per workspace. Full-display live view and raw CDP access are disabled. |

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

For a prebuilt container, sign in to GHCR with package read access. The image tag omits the leading `v`. Both Linux architectures use the same tag. For example, to start version 0.1.2 from a checkout, run the following in place of the build and start commands above.

```sh
version=0.1.2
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

Keep the run directory and management sockets private to the owner. For external access, supply a distinct `--mcp-port` and `--mcp-token-file` when opening each named workspace. Its authenticated `/mcp` listener uses the IP from `BUDEUL_BROWSER_LISTEN`. Publish only the required ports and give each agent its assigned endpoint and token.

## Test and release

- `scripts/check.sh` runs formatting, linting, unit tests, dependency checks, and offline Kubernetes checks.
- `scripts/e2e.sh` builds and tests Chromium in disposable containers. `qa/server-workspaces/run.sh` exercises [parallel workspaces](../qa/server-workspaces/README.md) on a local image.
- `qa/run.sh eval` evaluates agent tasks. `qa/run.sh bench` measures latency without a model. See the [QA guide](../qa/README.md) for prerequisites.
- The [release workflow](../.github/workflows/release.yml) builds and tests desktop packages and Linux images on pull requests to `main`. A matching `vMAJOR.MINOR.PATCH` tag publishes the archives, checksums, and container images after verification.

## Third-party notices

Desktop packages include the Electron license and Chromium third-party notices. The server image redistributes Debian packages under their individual licenses. The viewer includes noVNC (MPL-2.0). The [seccomp profiles](../deploy/k8s/seccomp) derive from containers-common (Apache-2.0).
