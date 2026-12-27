<a href="../README.md"><img src="../packaging/desktop/icon.svg" alt="budeul Browser home" width="36" height="36"></a>

# Desktop guide

[Overview](../README.md) · [CLI and MCP](agent-guide.md) · [Build from source](#build-from-source)

## Install

Download the package for your computer and `SHA256SUMS` from the [same release](https://github.com/budeul-ai/budeul-browser/releases). Run the commands below in the download directory. The desktop package includes Electron, the Rust daemon, and the CLI.

### macOS 13 or later on Apple Silicon

```sh
archive=budeul-browser-desktop-macos-arm64.zip
awk -v f="$archive" '$2 == f' SHA256SUMS | shasum -a 256 -c - && open "$archive"
```

Move `Budeul Browser.app` to Applications. The app uses an ad hoc signature. On first launch, macOS may ask you to confirm **Open Anyway** in **Privacy & Security**.

Add the CLI to your current shell. To keep it available in future shells, add the same line to your shell configuration.

```sh
export PATH="/Applications/Budeul Browser.app/Contents/MacOS:$PATH"
```

### Ubuntu Desktop 24.04 on amd64 or arm64

```sh
archive="budeul-browser-desktop-ubuntu-$(dpkg --print-architecture).deb"
awk -v f="$archive" '$2 == f' SHA256SUMS | sha256sum -c - &&
  sudo apt install "./$archive"
```

Open **budeul Browser** from the applications menu. The package puts `budeul-browser` on your `PATH`.

## Add site tools

Use matching desktop, CLI and daemon builds. Git and OpenSSH are required for Git-based installation over SSH. The Ubuntu package declares these dependencies. On macOS verify that `git --version` succeeds. [Install a site plugin](../plugins/README.md) as the desktop owner and use `workspace open <id> --plugins <id>` to grant its tools in a named workspace. A regular profile keeps its login and default tools. Use a separate public-search profile for Naver Map and Shopping.

## Choose a profile and workspace

The app starts in the `default` workspace of the `default` profile. Press **⌘1** on macOS or **Ctrl+1** on Ubuntu to open **All profiles**. The screenshots show the current source build. Releases up to v0.1.2 use the earlier workspace overview.

1. Choose **New Profile** for a separate account. Each profile has its own cookies and site storage.
2. Choose a profile to see its workspaces, including closed ones. Use [New Workspace](images/desktop-create-workspace.png) to start another task with the same sign-in. The dialog names the profile before you create anything.
3. Choose a workspace to switch tabs. The app remembers your last selection in each profile. When names repeat, use the workspace ID to tell them apart.

To find a conversation, press **/** in All profiles. Search by profile ID, workspace name or workspace ID. **Needs help** shows workspaces waiting for someone. Your filters stay in place as you browse profiles. Press Enter in the search field to focus the first available card, then Enter again to open it. Esc in the field clears your filters.

You can also use the [profile menu](images/desktop-profile-picker.png) at the bottom of the sidebar or the [workspace menu](images/desktop-workspace-picker.png) at the top. Switching views preserves control and MCP connections.

**Shared state matters.** Signing out or updating a cart in one workspace can affect other workspaces in that profile. Use a separate profile for each account or trust boundary.

If a launcher marks a profile **Public search only**, it uses a guest session. You can view running workspaces. Use the launcher to reopen them. The app disables workspace creation and direct control for these profiles.

## Delete closed workspaces or a profile

Open **All profiles**, choose a profile, then select **Delete…**. The dialog shows every closed named workspace in that profile, including ones hidden by search or **Needs help**. Check the ID under a repeated display name. Pick **Delete…** on one row or **Delete all closed…**, review the list, then choose **Delete permanently**. Cancel or press Esc to leave it unchanged.

- **Close Workspace** keeps its registration, thread link and history for later. A deletion removes those records and the workspace's private downloads and traces. It keeps the shared login, other workspaces and files exported elsewhere. The default workspace stays.
- **Delete profile…** removes the profile's saved login, site storage and all workspaces. First close every workspace in that profile, including its default workspace. The built-in `default` profile is protected. A newly created profile with the same ID starts signed out.

You can clean up public search profiles here too. If another client changes the selection, reopen the dialog to review the latest list. See [owner commands and MCP](agent-guide.md#delete-closed-workspaces-and-profiles).

## Take over a tab

When the agent [asks for help](images/desktop-help.png), choose **Take Control**, complete the step, and choose **Return to Agent**. The agent reads the page again before continuing. Other workspaces keep running. The overview hides page previews while you have control.

Closing the last tab or choosing **Close Workspace** ends that workspace’s session. Reopening starts a fresh session with its name, thread association, and profile sign-in intact. On macOS, closing the window keeps the app available in the Dock. Quitting with **⌘Q** or closing the Ubuntu window stops all connected workspaces.

## Find an open tab

Press **⌘⇧A** or **Ctrl+Shift+A** and type part of a title or host. Combine words to narrow the results, for example `tickets busan`. The sidebar shows matches in the current workspace. Use ↑ and ↓ to choose one. With direct control, press Enter to switch to it. Esc clears the search. A second Esc leaves the field.

## Keyboard shortcuts

| Action | macOS | Ubuntu |
| --- | --- | --- |
| All profiles | ⌘1 | Ctrl+1 |
| Back one level, then back to the browser | Esc | Esc |
| Move between cards and select | ← or →, then Enter | ← or →, then Enter |
| Cycle open profiles | ⌥S | Alt+S |
| Toggle sidebar | ⌘⇧S | Ctrl+Shift+S |
| Search tabs | ⌘⇧A | Ctrl+Shift+A |
| Next or previous tab | Ctrl+Tab or Ctrl+Shift+Tab | Ctrl+Tab or Ctrl+Shift+Tab |
| Address bar | ⌘L | Ctrl+L |
| New or close tab | ⌘T or ⌘W | Ctrl+T or Ctrl+W |
| Back or forward | ⌘[ or ⌘] | Alt+← or Alt+→ |
| Reload | ⌘R | Ctrl+R |
| Paste | ⌘V | Ctrl+V |
| Toggle full screen | ⌃⌘F | F11 |

The green border follows the edges of the tab while the agent has control. Sora shows the current or most recent action in a small bubble. For example, `snapshot` reads the screen and `act.click` attempts a click. The bubble shows the operation, never the target or the typed value. Place and product lookups distinguish search from detail. Other plugins show `plugin.run` to keep custom names and internal steps private. A short action can stay visible for one second. Fast batches show the latest step. Check the page or the tool result to confirm success.

Hover over Sora to see the content beneath her. Taking control hides the overlay. The system’s reduced motion setting keeps the border and assistant still. The Linux server image runs without Electron or these character assets.

On a new tab Sora waves, listens as you type an address, and celebrates a successful **Copy MCP Command**. Different poses mark help requests, errors, closed workspaces and empty search results.

## Background startup

Agents can start the app in an existing graphical session without interrupting the person typing. Check `budeul-browser health --ready` first. If the app is stopped, use the command for your platform.

```sh
# macOS
open -gn "/Applications/Budeul Browser.app" --args --background
```

```sh
# Ubuntu Desktop
nohup /usr/lib/budeul-browser/runtime/budeul-engine --background </dev/null >/dev/null 2>&1 &
```

macOS opens the window behind the active app. X11 starts minimized. Wayland starts the tabs and waits to show the window. Click the app icon or launch with `--show` to bring it forward. Reconnecting from the CLI or MCP preserves window state.

## Updates and data

Quit the app before replacing it. Desktop data lives in `~/Library/Application Support/Budeul Browser` on macOS and `${XDG_DATA_HOME:-$HOME/.local/share}/budeul-browser` on Linux. For a custom location, set `BUDEUL_BROWSER_DESKTOP_HOME` to the same absolute path for both the app and CLI.

The default workspace keeps its existing paths. Other workspaces store records under `profiles/<profile>/workspaces/<workspace>/`. Electron keeps existing `native-profile/` directories and uses a unique `native-profile-<id>/` for newly created named profiles. Earlier Chromium data stays in `profile/`. You may need to sign in again after switching engines.

## Build from source

The [Browser icon](../packaging/desktop/icon.svg) uses the budeul willow leaf as a compass needle. The desktop shell and Ubuntu launcher use this SVG directly. The macOS build generates all Dock and Finder icon sizes from it. After editing the SVG, refresh the small PNG for MCP clients and Linux windows on macOS before building the Rust binaries.

```sh
sips -s format png -Z 32 packaging/desktop/icon.svg --out packaging/desktop/icon-32.png
```

For the [repository preview](images/social-preview.png), capture [the preview page](images/social-preview.html) at 1280×640 CSS pixels with a scale factor of 1.

Use the [pinned Rust toolchain](../rust-toolchain.toml), Python 3, and curl. The [packaging scripts](../scripts/electron.sh) verify Electron downloads and cache them in `target/desktop-cache`. Set `BUDEUL_BROWSER_ELECTRON_CACHE` to change the cache directory.

On Apple Silicon, install the Xcode command line tools and run the following from the repository root.

```sh
cargo build --locked --release -p nb-daemon -p nb-cli
scripts/package-macos.sh target/release target/desktop-dist
qa/run.sh desktop --macos-archive target/desktop-dist/budeul-browser-desktop-macos-arm64.zip
```

On Ubuntu 24.04, install binutils, dpkg, unzip, and CA certificates. Build for the host architecture.

```sh
arch=$(dpkg --print-architecture)
case "$arch" in
  amd64) target=x86_64-unknown-linux-musl ;;
  arm64) target=aarch64-unknown-linux-musl ;;
  *) exit 1 ;;
esac
scripts/build.sh "--$arch"
scripts/package-ubuntu.sh "$arch" "target/$target/release" target/desktop-dist
```

Install the resulting DEB on a test desktop, then run `qa/run.sh desktop --bin-dir /usr/lib/budeul-browser` in that graphical session. The [QA guide](../qa/README.md) covers X11 and Wayland checks.
