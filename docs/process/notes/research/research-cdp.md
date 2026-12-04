# CDP browser driver research: findings (checked 2026-12-03/04)

## How to read this

Nothing was built or executed. Every fact below comes from reading source at a pinned revision, a fetched web page, or a registry/GitHub API response. Runtime behaviour is therefore unverified throughout; items I could not confirm even by reading are marked **UNVERIFIED** or **INFERENCE**.

CDP facts were read from the PDL files in the Chromium tree (the source the chromedevtools.github.io reference is generated from), not from the rendered site.

Source tags used after each bullet:

| Tag | Repository and revision | URL base |
| --- | --- | --- |
| CR | chromium/chromium tag `158.0.8127.107` (current Linux stable per chromiumdash) | `https://github.com/chromium/chromium/blob/158.0.8127.107/<path>` |
| AB | vercel-labs/agent-browser tag `v0.45.0`, commit `f0a9835` (latest tag); paths relative to `cli/src/native/` | `https://github.com/vercel-labs/agent-browser/blob/v0.45.0/cli/src/native/<file>` |
| PW | microsoft/playwright main `031ea3e` (2026-12-02; latest release v1.65.2); paths relative to `packages/playwright-core/src/server/` unless a longer path is given | `https://github.com/microsoft/playwright/blob/031ea3ec9c405e52849267055b08b612bc456483/<path>` |
| PPTR | puppeteer/puppeteer main `231e17c` (latest tag puppeteer-v26.0.0) | `https://github.com/puppeteer/puppeteer/blob/231e17c90148c9188b4c18c20bae868bc55f4845/<path>` |
| CO | mattsse/chromiumoxide `afcc3a4` (2026-04-03) | |
| HC | rust-headless-chrome `0a5c307` (tag 1.0.22) | |
| BU013 / BU1 | browser-use `2cc7189` (0.13.14) / `f109c38` (tag 1.0.11) | |
| SH | browserbase/stagehand `3d901dc` (tag `@browserbasehq/stagehand@4.5.0`) | |

Local clones are under `/private/tmp/claude-501/s/554881358648/scratchpad/research-cdp/` (Chromium files individually in `/private/tmp/claude-501/s/554881358648/scratchpad/research-cdp/chromium-files/`, named by path with `/` replaced by `_`).

---

## 1. `--remote-debugging-pipe` on Linux

**File descriptors and framing**
- Chromium reads protocol messages on fd 3 and writes on fd 4. [CR `content/public/browser/devtools_agent_host.h:71-74` (`kReadFD = 3; kWriteFD = 4`), `:154-157`; `content/public/common/content_switches.cc:592-596`]
- Default framing is JSON with each message terminated by a single NUL byte, in both directions. [CR `content/browser/devtools/devtools_pipe_handler.cc:290-298` writer, `:311-351` reader]
- A second framing exists: `--remote-debugging-pipe=cbor` switches to CBOR envelopes with a length header. [CR `devtools_pipe_handler.cc:300-309, 356-391, 397-428`; `content_switches.cc:592-596`]
- Receive buffer is capped at 100 MB (the connection is closed beyond it); writes go out in 64 KiB packets. [CR `devtools_pipe_handler.cc:44-45, 323-327`]
- `--remote-debugging-io-pipes` (passing other handles) is Windows-only; on Linux the fds are always 3 and 4. [CR `content/browser/devtools/devtools_agent_host_impl.cc:220-235`; `content_switches.cc:969-972`]

**Same protocol, browser-level target**
- The pipe handler attaches its client to a browser agent host (`DevToolsAgentHost::CreateForBrowser`), the same target type the WebSocket `/devtools/browser` endpoint attaches to. [CR `devtools_pipe_handler.cc:397-428, 448-451`; `content/browser/devtools/devtools_http_handler.cc:79, 881-894`]
- Playwright runs exactly the flat-session model over the pipe: `Browser.getVersion`, then `Target.setAutoAttach {autoAttach:true, waitForDebuggerOnStart:true, flatten:true}` on the root session. [PW `chromium/crBrowser.ts:75, 91, 98`]
- The pipe client is treated as trusted: `AllowUnsafeOperations()` returns true. [CR `devtools_pipe_handler.cc:471-473`]

**Reachability and TCP**
- With only `--remote-debugging-pipe`, no TCP listener is started. The HTTP server starts only when `--remote-debugging-port` parses as a port, and the newer "approval mode" server is skipped once the pipe has started (`if (!debugging_server_started && …)`). [CR `chrome/browser/devtools/remote_debugging_server.cc:353-361, 363-395, 399-417`]
- No `DevToolsActivePort` file and no "DevTools listening on ws://" line are involved in the pipe path; both belong to the HTTP handler. [CR `devtools_http_handler.cc:303, 312`]
- **INFERENCE**, not verified: "only the launching process can reach it". The fds are inherited at spawn and there is one client; Chromium gives the pipe no name. Whether another same-uid process can reach the fds through `/proc/<pid>/fd` is general Unix behaviour I did not check.
- When the pipe closes or a read fails, Chrome exits: on-disconnect is `ChromeDevToolsManagerDelegate::CloseBrowserSoon`, which calls `chrome::ExitIgnoreUnloadHandlers()`. [CR `remote_debugging_server.cc:325-328`; `chrome/browser/devtools/chrome_devtools_manager_delegate.cc:613-621`; `devtools_pipe_handler.cc:186-193, 453-456`]

**Headful**
- The code path above is the regular `chrome/` browser, not only headless shell (headless shell has its own equivalent). [CR `remote_debugging_server.cc:337-424`; `headless/lib/browser/headless_devtools.cc:127-146`]
- Playwright passes `--remote-debugging-pipe` for headed and headless launches alike; `--headless` is added separately. [PW `chromium/chromium.ts:331-340, 353-354`]

**Chrome 136 `--user-data-dir` restriction**
- The restriction covers both switches. Chrome blog (Will Harris, 2025-03-17): "from Chrome 136 we're making changes to the behavior of `--remote-debugging-port` and `--remote-debugging-pipe`"; they "must now be accompanied by the `--user-data-dir` switch to point to a non-standard directory". Stated reason: cookie theft through remote debugging. [https://developer.chrome.com/blog/remote-debugging-port]
- In source the default-directory check is compiled in only for Google Chrome branding (`#if BUILDFLAG(GOOGLE_CHROME_BRANDING)`); in a Chromium build it is reachable only through a testing override. [CR `remote_debugging_server.cc:160-183`]
- The blog says Chrome for Testing keeps the old behaviour; it does not mention Chromium. [same blog URL]
- "Default" means `DIR_USER_DATA == GetDefaultUserDataDirectory()`, so any other `--user-data-dir` passes, including a persistent one. [CR `chrome/common/chrome_paths.cc:524-540`]
- Failure messages on stderr: "DevTools remote debugging requires a non-default data directory. Specify this using --user-data-dir." and "DevTools remote debugging is disallowed by the system admin." (policy pref `kDevToolsRemoteDebuggingAllowed`). [CR `chrome/browser/browser_process_impl.cc:1111-1141`]

**Who launches this way**
- Playwright: always, for Chromium. stdio is `['ignore','pipe','pipe','pipe','pipe']`, transport is `new PipeTransport(stdio[3], stdio[4])`, message is `JSON.stringify` plus `'\0'`. It refuses a user-supplied debugging flag ("Playwright manages remote debugging connection itself."). [PW `chromium/chromium.ts:331-348`; `browserType.ts:224, 273-278, 336-338`; `packages/utils/processLauncher.ts:136`; `pipeTransport.ts:55-91`]
- Puppeteer: optional (`pipe: true`); otherwise `--remote-debugging-port=0`. [PPTR `packages/puppeteer-core/src/node/ChromeLauncher.ts:90-104`; `node/PipeTransport.ts:64-95`; `packages/browsers/src/launch.ts:427-431`]
- Not using the pipe: agent-browser (`--remote-debugging-port=0` and polling `DevToolsActivePort`), chromiumoxide, headless_chrome, browser-use, Stagehand. [AB `cdp/chrome.rs:467-483, 994-997, 1052-1082`; CO `src/browser/config.rs:379-380`; HC `src/browser/process.rs:339-345`; BU1 `browser_use/browser/local.py:333`; SH `packages/sdk-ts/src/browser/localBrowser.ts:40, 202-204`]

---

## 2. Rust CDP options

| Crate | Licence | Latest release | Maintenance | Runtime | Pipe | Types usable alone |
| --- | --- | --- | --- | --- | --- | --- |
| chromiumoxide | MIT OR Apache-2.0 | 0.9.1, 2026-02-25 | Last commit 2026-04-03; 46 open issues, 22 open PRs; PR #342 (2026-11-22) unreviewed | tokio only (async-std removed in 0.9.0) | No. WebSocket only; issue #294, PR #325 open (Unix only) | Yes: `chromiumoxide_cdp` + `chromiumoxide_types` |
| chromey (spider-rs fork) | MIT OR Apache-2.0 | 3.0.0, 2026-11-20 | Active, 3 open issues | tokio + tokio-tungstenite 0.29 | No | Yes: `chromey_cdp` / `chromey_types`; top crate is heavy |
| headless_chrome | MIT | 1.0.22, 2026-06-11 | 142 open issues | Synchronous threads, tungstenite | No | No (types generated in `build.rs`, not a separate crate) |
| cdp-protocol (oh0123/cdp-rs) | MIT | 0.3.2, 2026-07-02 | 3,171 downloads | none (types only) | n/a | Yes; generated from Chrome 146.0.7680.165; no catch-all event |
| ferridriver | MIT OR Apache-2.0 | 0.8.1, 2026-11-24 | 7 stars | tokio | **Yes** (only one verified) | Not assessed |
| agent-browser's client | Apache-2.0 | v0.45.0, 2026-11-24 | Active | tokio + tokio-tungstenite 0.24 | No | Not a library (binary crate; crates.io `agent-browser` is 0.19.0) |

**chromiumoxide**
- Transport is WebSocket only; the WS URL is scraped from stderr. [CO `src/conn.rs:22-55`; `src/browser/mod.rs:534-566`]
- `chromiumoxide_types` depends on serde and serde_json only and defines `Method`, `Command` (associated `Response`), `Request`, `Response`, `Message<T>`. [CO `chromiumoxide_types/src/lib.rs:9-25, 47-55, 107-152, 190-210`]
- `chromiumoxide_cdp` has no tokio or tungstenite dependency, but lists the generator crate `chromiumoxide_pdl` as a normal dependency (bringing regex, quote, proc-macro2, heck) although only `tests/generate.rs` uses it. The generated file is checked in: `chromiumoxide_cdp/src/cdp.rs`, 111,037 lines, 5.19 MB. [CO `chromiumoxide_cdp/Cargo.toml`; file size by `wc`]
- Pinned protocol is `Revision(1566079)`. That is about M145 (**INFERENCE** from branch positions: M156 branched at 1706539, stable 158.0.8127.107 is at 1727472). [CO `chromiumoxide_cdp/src/lib.rs:34`]
- The generator is callable on its own (`chromiumoxide_pdl::build::Generator`), but its output hard-codes `chromiumoxide_types::`. [CO `chromiumoxide_pdl/src/build/generator.rs:56-163, 481-517`]
- Known typed-decoding failures: closed enums and the untagged `Message<T>` produce "data did not match any variant of untagged enum Message" (issues #167, #243, #266 still open); a Chrome 157 change to `Network.ClientSecurityState` drops every `requestWillBeSentExtraInfo` (PR #342); `Page.getFrameTree` fails on omitted experimental fields (#335); unparsable responses are dropped and surface as a 30 s timeout (PR #343). [CO `cdp.rs:86854, 111029-111036`; `chromiumoxide_types/src/lib.rs:202-210`; GitHub issue/PR numbers as given]
- Compile time: **UNVERIFIED** (nothing was built).

**headless_chrome**
- Uses the legacy non-flat session model (`Target.sendMessageToTarget`). [HC `src/browser/transport/mod.rs:144-151, 285-300`; `src/browser/tab/mod.rs:221`]
- Types are generated at build time by `auto_generate_cdp` 0.4.6, whose LICENSE file is GPL-3.0, which pins devtools-protocol r1510116 (about M142), needs rustfmt, and downloads the JSON unless `offline` is set. The licence implication for dependants is **UNVERIFIED**. [HC `build.rs`, `src/protocol.rs:1`; auto_generate_cdp `b794d55`]

**ferridriver (the one verified Rust pipe transport)**
- A socketpair is dup2'd onto fds 3 and 4 in `pre_exec`; framing is NUL-delimited JSON on tokio; the file is 530 lines. [ferridriver `0730861`, `crates/ferridriver/src/backend/cdp/pipe.rs:1-40, 157-194`]

**What agent-browser uses**
- No CDP crate. Its own `CdpClient` over tokio-tungstenite: `send_command(method: &str, params: Option<Value>, session_id: Option<&str>) -> Result<Value, String>` with an atomic id, one oneshot per command, 30 s timeout; a reader task routes responses by id and events to per-session routes plus a `broadcast::channel(4096)`. [AB `cdp/client.rs:338-355, 412-433, 468-639, 750-822`]
- Types are hand-written serde structs (about 50). Call-site counts outside tests: 175 `.send_command(` with raw `Value`, 77 `.send_command_no_params(`, 99 typed. [AB `cdp/types.rs:53-97`; grep counts]
- The string `remote-debugging-pipe` does not occur in its source. [grep over AB]

**Other crates seen only as registry metadata** (quality **UNVERIFIED**): `rustenium-cdp-definitions` 0.1.2, `browser-protocol` + `js-protocol` 0.1.6, `agito-protocol` 0.3.0, `chromia-cdp` 0.2.4, `cdpkit` 0.7.2, `cdp-driver` 0.5.0, `cdp-lite` 0.3.2, `yosoi-chromiumoxide-cdp` 0.10.0-yosoi.m153.1, `rho-browser` 0.1.0 (2026-12-03, describes itself as "over the CDP pipe").

**Is "own transport + generated types" the practical route?** (the question asks)
- The transport half is small in the two codebases that did it: ferridriver's pipe is 530 lines, and agent-browser's whole client (framing, id matching, session routing, event fan-out) is one file. The pipe framing is NUL-terminated JSON with a 100 MB cap (section 1).
- The types half is where existing options are weak for a current Chromium: the maintained generated-type crates sit at M145–M146 against stable M158, and chromiumoxide's closed enums turn protocol additions into decode failures.
- agent-browser, the measured 2–17 ms driver, does not use generated types at all for most calls. So both "own transport + a types crate" and "own transport + hand-written types for the methods used" have a working precedent; no precedent was found for a widely used Rust crate giving pipe transport and current types together.

---

## 3. How existing drivers build the snapshot

### 3a. agent-browser v0.45.0

**Calls and order**
- `DOM.enable`, `Accessibility.enable`, then `Page.getFrameTree` to read each frame's loaderId. [AB `snapshot.rs:371-424, 443-446, 959-968`]
- One `Accessibility.getFullAXTree` per frame: `{}` on a dedicated OOPIF session, or `{frameId}` on the parent session. [AB `snapshot.rs:464-470`; `element.rs:1063-1077`]
- A second `Page.getFrameTree` after the fetch; if the loader changed, it errors with "The document changed while the snapshot was being captured…". [AB `snapshot.rs:474-488`]
- No `DOM.getDocument` and no `DOMSnapshot` anywhere in the snapshot path. Ignored nodes are dropped (except `RootWebArea`), `InlineTextBox` is dropped, consecutive `StaticText` is merged. [AB `snapshot.rs:1579-1713`]
- Options are `selector, interactive, compact, depth, urls`; there is no viewport option. [AB `snapshot.rs:181-187`]

**Refs**
- A node gets a ref if its role is in `INTERACTIVE_ROLES` (button, link, textbox, checkbox, radio, combobox, listbox, menuitem variants, option, searchbox, slider, spinbutton, switch, tab, treeitem, DisclosureTriangle, ColorWell, Iframe), is a table cell role, is a content role with a name, or was found by the cursor scan. [AB `snapshot.rs:105-128, 720-839`]
- The ref is `e{N}` from a monotonic counter and is reused across snapshots for the same (page session, frame, backendNodeId) within the same document. [AB `snapshot.rs:793-802`; `element.rs:231-257`]
- Each ref stores backend_node_id, role, name, nth, selector, frame_id and the document it was issued in as `(session, loaderId)`. [AB `element.rs:10-20`]

**Why refs fail after navigation**
- Before and after resolving a ref, it compares the stored `(session, loaderId)` with the current `Page.getFrameTree` loaderId and fails with "Ref @eN is from a document that is no longer loaded (the page navigated or the frame was removed). Take a new snapshot and use a fresh ref." This is polling at use time, not event-driven. [AB `element.rs:551-588, 693-720`]
- Same-document navigations keep the loaderId, so refs survive them. If the backendNodeId no longer resolves inside the same document, it re-queries the AX tree by role, name and nth. [AB `element.rs:652-668, 1092+`]

**Iframes**
- An AX node with role `Iframe` gets a ref; the child frame is found with `DOM.describeNode {backendNodeId, depth:1}` (`contentDocument.frameId` or `node.frameId`); its snapshot is spliced under the iframe line with two more spaces of indent, to a depth of 4. Failures are skipped silently. [AB `snapshot.rs:369, 613-679, 982-1012`]
- OOPIFs: `Target.setAutoAttach {autoAttach:true, waitForDebuggerOnStart:true, flatten:true}` on the browser and every page session; `Target.attachedToTarget` with type `iframe` is recorded as `iframe_sessions[targetId] = sessionId`, with the comment "For OOPIF targets, Chrome uses the frameId as the targetId". [AB `browser.rs:1308-1321, 1343-1359`; `actions.rs:783-788, 2414-2446`]

**Shadow DOM**
- No special handling in the AX path; refs are backendNodeIds resolved with `DOM.resolveNode`. The cursor scan walks open roots only (`if (el.shadowRoot) scan(el.shadowRoot)`). [AB `snapshot.rs:1386`]
- **UNVERIFIED**: that Chromium's AX tree includes content of closed shadow roots.

**Elements clickable only through JS or CSS cursor**
- A page-side scan runs on the top document only (comment: "child frames don't share the top document's DOM or backendNodeIds"). [AB `snapshot.rs:539-547, 1322-1530`]
- Candidate if computed `cursor` is `pointer`, or it has an `onclick` attribute or property, or `tabindex` other than -1, or is contenteditable. Elements that only inherit pointer from a pointer parent and zero-size elements are dropped; hidden radio/checkbox inputs inside labels are promoted. [AB `snapshot.rs:1405-1441, 1552-1577`]
- Mapping to backendNodeId costs one `DOM.describeNode {objectId}` per candidate (in parallel) after `Runtime.evaluate`, two `Runtime.callFunctionOn` and `Runtime.getProperties`. [AB `snapshot.rs:1465-1527`]
- It does not use `getEventListeners`, so a handler added with `addEventListener('click')` on an element without a pointer cursor is not detected. [grep over AB]
- For unnamed or duplicate-named controls it adds a hint from SVG `use` href, icon class, image file name, `data-testid`/`name`/`id`, or nearest row text. [AB `snapshot.rs:686-717, 902-956`]

### 3b. Playwright

- The snapshot is built by injected JavaScript walking the DOM, not by the CDP Accessibility domain. [PW `packages/injected/src/ariaSnapshot.ts:81-222`]
- "ai" mode: visibility `ariaOrVisible`, refs for interactable elements, generic roles kept, cursor-pointer marked. [PW `packages/injected/src/ariaSnapshot.ts:58-71`]
- A ref is issued only if the element's box is visible and it receives pointer events. It is cached on the DOM element as `element._ariaRef = {role, name, ref}`, and a new `e<N>` is minted when role or name changes. [PW `packages/injected/src/ariaSnapshot.ts:224-237`]
- Refs resolve through an `aria-ref` selector engine against the map of the **last** snapshot only, and require `element.isConnected`. [PW `packages/injected/src/injectedScript.ts:319-332, 767-773`]
- Child frames: refs are prefixed `f<frameSeq>`; the server fetches each child frame through `aria-ref=<ref> >> internal:control=enter-frame >> …` and merges it under the iframe node. A main frame gets a new seq on navigation so old refs "do not accidentally resolve to elements in the new one". [PW `page.ts:1135-1195`; `frameSelectors.ts:109-121`; `frames.ts:273-277`]
- Shadow DOM: slots and `element.shadowRoot` are walked, which means open roots only. Docs: "Closed-mode shadow roots are not supported." [PW `packages/injected/src/ariaSnapshot.ts:176-188`; `docs/src/locators.md:704`]
- `[cursor=pointer]` comes from computed style; an optional `[box=x,y,w,h]` comes from `getBoundingClientRect`. [PW `packages/injected/src/ariaSnapshot.ts:504-513`; `packages/injected/src/domUtils.ts:169-189`]
- Public API on main and in v1.65.2: `page.ariaSnapshot({mode: 'ai' | 'default', depth, boxes})`. [PW `client/page.ts:942-943`; v1.65.2 `packages/playwright-core/src/client/page.ts:941-947`, fetched from raw.githubusercontent.com]

**`_snapshotForAI` and the incremental mode (timeline by tag)**
- v1.58.0: `_snapshotForAI({track?})` returns `{full, incremental?}`. Nodes are matched by ref; an unchanged ref'd subtree renders as `- ref=eN [unchanged]`, changed roots are prefixed `<changed>`. [v1.58.0 `client/page.ts:875-876`; `packages/injected/src/ariaSnapshot.ts:501-672`; `server/page.ts:989-1042`]
- v1.60.0: `_snapshotForAI` is gone from the client; incremental code is still in the injected script.
- v1.62.0 through v1.65.2 and main: no occurrence of "incremental" in `packages/`, and no `_snapshotForAI`. [grep at each tag]

### 3c. Stagehand and browser-use

**Stagehand v4.5.0.** Its CDP layer ("understudy") runs inside a Chrome extension service worker loaded with `Extensions.loadUnpacked`. The snapshot combines `DOM.getDocument {depth:-1, pierce:true}` per session (with shallower retries on "CBOR: stack limit exceeded") with `Accessibility.getFullAXTree {frameId}` per frame on the owning session, stitched with `DOM.getFrameOwner`. Ids are `"<frameOrdinal>-<backendNodeId>"`, but actions go through a map to absolute XPaths that are re-resolved at action time, and the cache is replaced only by the next snapshot, so by code reading a ref can outlive a navigation. There is no geometry, no viewport mode and no clickable heuristic. Click is `DOM.scrollIntoViewIfNeeded`, the `DOM.getBoxModel` centre, and three `Input.dispatchMouseEvent` calls sent together, with no hit test; typing uses `Input.insertText`; file upload injects base64 instead of `DOM.setFileInputFiles`; no dialog handler was found (grep only). [SH `packages/sdk-ts/src/cdpClient.ts:1074-1102`; `packages/extension/understudy/a11y/snapshot/domTree.ts:7-13, 41-140`; `a11yTree.ts:22-50`; `capture.ts:409, 432, 798-922`; `packages/extension/services/actService.ts:461-499`; `understudy/locator.ts:56-130, 336-403, 593-639`]

**browser-use.** Version 1.0 (2026-11-10) deleted the DOMSnapshot engine, the clickable detector and the viewport threshold; the model now writes Python against raw CDP, and `bu.state()` is `Accessibility.getFullAXTree` with backendNodeIds as ids, a 3000-character head/tail budget in place of viewport filtering, and no cross-origin frames. The 0.x line (last 0.13.14) is the only driver examined with a viewport-filtered snapshot: four parallel requests per target (`DOMSnapshot.captureSnapshot` with paint order and DOM rects and ten computed styles, `DOM.getDocument {depth:-1, pierce:true}`, per-frame `Accessibility.getFullAXTree`, `Page.getLayoutMetrics`), joined on backendNodeId, with the backendNodeId itself shown to the model as the element index and "Element index N not available - page may have changed." when it is gone. [BU1 `MIGRATING.md:3-8, 106`; `browser_use/ax.py:463-490, 643-665`; BU013 `browser_use/dom/service.py:570-655, 745-811`; `dom/enhanced_snapshot.py:17-29`; `dom/serializer/serializer.py:649-658`; `browser/session.py:2501-2514`]

---

## 4. Viewport awareness

**What CDP offers** (PDL under CR `third_party/blink/public/devtools_protocol/domains/`)
- `Accessibility.AXNode` has no bounds or geometry field. Its fields are nodeId, ignored, role, chromeRole, name, description, value, properties, parentId, childIds, backendDOMNodeId, frameId. [CR `Accessibility.pdl:179-206`]
- `DOMSnapshot.captureSnapshot` returns, in one call, per-node backendNodeId, `bounds`, optional paint order, offset/scroll/client rects, `isClickable`, and per-document scroll offset and content size. [CR `DOMSnapshot.pdl:150-250, 295-319`]
- Its bounds are document coordinates (scroll-independent), it forces a layout update, and it visits only the session's local frames, so each OOPIF needs its own call on its own session. [CR `third_party/blink/renderer/core/inspector/inspector_dom_snapshot_agent.cc:177-189, 300-301, 328-335, 445-451`]
- `DOM.getContentQuads` (experimental) returns viewport-relative quads, possibly several for inline nodes; `DOM.getBoxModel` is the older single-box form. Both are one call per node. [CR `DOM.pdl:360, 374`]
- `DOM.getNodeForLocation {x, y, includeUserAgentShadowDOM, ignorePointerEventsNone}` is a hit test returning backendNodeId and frameId. [CR `DOM.pdl:431`]
- Partial AX fetches exist: `getPartialAXTree`, `getRootAXNode`, `getChildAXNodes`, `getAXNodeAndAncestors`, `queryAXTree {accessibleName, role}`; `getFullAXTree` takes `{depth, frameId}`. [CR `Accessibility.pdl:216-282`]
- `getFullAXTree {frameId}` resolves the frame only among the session's own frames; an OOPIF frameId on the parent session returns "Frame with the given frameId is not found." [CR `third_party/blink/renderer/modules/accessibility/inspector_accessibility_agent.cc:221-254`]
- The PDL notes that enabling Accessibility "can impact performance until accessibility is disabled". [CR `Accessibility.pdl:211-213`]

**Cost**: no measured figures were found for any of these calls. **UNVERIFIED**. The only cost evidence is indirect: browser-use limits its computed-style list with the comment that a short list "prevents Chrome crashes on heavy sites", and sets a 10 s timeout with one retry. [BU013 `dom/enhanced_snapshot.py:17-29`; `dom/service.py:590-655`]

**How the one viewport-filtering driver does it (browser-use 0.13.14)**
- Visibility is computed from DOMSnapshot data alone: CSS display/visibility/opacity, then walking frames outward adding iframe bounds and subtracting `scrollRects`, then testing against `clientRects` with a vertical margin of ±1000 px (`viewport_threshold`, not a profile option). [BU013 `browser_use/dom/service.py:64, 252-355`]
- Bounds are divided by device pixel ratio from `Page.getLayoutMetrics`. [BU013 `dom/service.py:222-250`; `dom/enhanced_snapshot.py:153-163`]
- The serializer drops invisible nodes except scrollable containers, shadow hosts, file inputs and nodes with aria-* attributes; a paint-order occlusion filter is on by default; the model is told "X pages above, Y pages below". [BU013 `dom/serializer/serializer.py:512-553`; `dom/serializer/paint_order.py:165-225`; `browser/watchdogs/dom_watchdog.py:796-826`]
- Interactive detection is a chain ending in `cursor: pointer`, with JS click listeners found through `getEventListeners` (`includeCommandLineAPI`), skipped above 10,000 elements. DOMSnapshot's `isClickable` is parsed but not used by the detector. [BU013 `dom/serializer/clickable_elements.py:39-244`; `dom/service.py:34-36, 465-568`]

**The others**
- agent-browser, Stagehand, browser-use 1.0 and Playwright have no viewport-only snapshot. Playwright can print `[box=…]` per node without filtering. agent-browser uses geometry only at action time. [AB `snapshot.rs:181-187`; PW `packages/injected/src/ariaSnapshot.ts:507-513`]
- **UNVERIFIED**: an IntersectionObserver-based injected approach (no driver examined uses one); whether a root `getFullAXTree` includes same-process child-frame content (all three AX-based drivers call it per frame).

---

## 5. Acting reliably

### Click

**Playwright** [PW, all under `packages/playwright-core/src/server/` unless noted]
1. Retry loop with waits of 0, 20, 100, 100, 500 ms on not-visible, outside-viewport, intercepted, or missing state. [`dom.ts:328-381`]
2. Wait for element states visible, enabled, stable, non-inert; "stable" means the same `getBoundingClientRect` across animation frames. [`dom.ts:400-521`; `packages/injected/src/injectedScript.ts:698-760`]
3. `DOM.scrollIntoViewIfNeeded {objectId, rect}`; on forced retries it cycles alignment through protocol, end, center, start. [`chromium/crPage.ts:1286-1297`; `dom.ts:383-398`]
4. `DOM.getContentQuads {objectId}`, plus the frame's offset for OOPIFs; quads are clipped to the viewport, must have area above 0.99, and the middle of the first quad is used, rounded. [`dom.ts:256-307, 455`; `chromium/crPage.ts:1275-1314`]
5. Hit-target check per ancestor frame using `elementsFromPoint`, and an interceptor that blocks the trusted events if the hit target is wrong at dispatch time. [`dom.ts:949-985`; `packages/injected/src/injectedScript.ts:1037-1061, 1153-1215`]
6. `Input.dispatchMouseEvent` `mouseMoved`, `mousePressed`, `mouseReleased`, sent back-to-back and awaited together, on the page's main session. [`input.ts:263-289`; `chromium/crInput.ts:105-155`; `chromium/crPage.ts:102-104`]
7. All of it wrapped in `waitForSignalsCreatedBy` (section 6). [`dom.ts:482`]

**agent-browser v0.45.0** [AB]
1. Check the ref's document is current, before and after resolution. [`element.rs:693-720`]
2. `DOM.resolveNode {backendNodeId}`, then page JS: `scrollIntoViewIfNeeded(true)`, a settle loop of double rAF or 100 ms up to 5 times, up to two `scrollIntoView({block:'center'})` passes, and an actionability check ("not visible", "disabled", "outside the viewport"). [`element.rs:611-691, 821-892, 1311-1396`]
3. `DOM.getContentQuads {backendNodeId}`, centre of the largest quad rounded to whole pixels. [`click_point.rs:155-195, 238-243`]
4. Hit test with `DOM.getNodeForLocation` at the point plus `visualViewport.pageX/pageY` from `Page.getLayoutMetrics`; accepted if the receiver is the ref, an element that activates it, or the frame it embeds; otherwise an error naming the covering element. [`click_point.rs:81-148, 248-306`]
5. `mouseMoved`, then `mousePressed`/`mouseReleased` per click count, each awaited individually. Each wait races against `Page.javascriptDialogOpening`, because an open dialog blocks the input acknowledgement; the pending release is sent after the dialog is handled. [`interaction.rs:947-1137`]
6. For OOPIFs the events are dispatched on the frame's own session. [`element.rs:753-817`]

**Protocol facts**
- Mouse coordinates are "relative to the main frame's viewport in CSS pixels". [CR `third_party/blink/public/devtools_protocol/domains/Input.pdl:173-175`]
- Mouse and key command responses are sent when the renderer acknowledges the input event. [CR `content/browser/devtools/protocol/input_handler.cc:845-880`]

### Typing, including Korean

- `Input.insertText` focuses the widget and calls `ImeCommitText` on it. The PDL describes it as emulating "inserting text that doesn't come from a key press, for example an emoji keyboard or an IME". It is marked experimental. [CR `input_handler.cc:1291-1314`; `Input.pdl:141-146`]
- Playwright `type`: characters present in the US keyboard layout go as keydown/keyup; anything else, Hangul included, goes as `Input.insertText` one character at a time. [PW `input.ts:111-122`; `chromium/crInput.ts:56-91`]
- Playwright `fill`: selects the existing text and sends one `Input.insertText` with the whole value; date, time, color and range inputs are set directly with input and change events. [PW `dom.ts:629-653`; `packages/injected/src/injectedScript.ts:905-936`]
- Playwright's docs on `keyboard.insertText`: "Dispatches only `input` event, does not emit the `keydown`, `keyup` or `keypress` events." [PW `docs/src/api/class-keyboard.md:170-173`]
- Puppeteer `sendCharacter` is `Input.insertText`. [PPTR `packages/puppeteer-core/src/cdp/Input.ts:175-177`]
- agent-browser `fill`: focus, clear, one `Input.insertText`. `type`: newline and tab as key events, every other character through `Input.insertText`. [AB `forms.rs:749-785`; `interaction.rs:293-306, 346-412`]
- `Input.imeSetComposition` exists (experimental) and calls `ImeSetComposition`. None of Playwright, Puppeteer or agent-browser calls it. Its PDL comment says "Use imeCommitComposition to commit the final text", but no such command exists in `Input.pdl`. [CR `input_handler.cc:1316-1369`; `Input.pdl:148-162`; grep over the three drivers]
- **UNVERIFIED**: whether `insertText` fires `compositionstart`/`compositionend` in the page, and therefore how a page that depends on composition or key events for Hangul reacts.

### Select, files, dialogs, downloads, popups

- **Select**: both do it in page JavaScript, not through input events. agent-browser also handles ARIA combobox/listbox with synthetic pointer events and waits up to 40 × 50 ms for `[role=option]`. [PW `dom.ts:596-621`; `packages/injected/src/injectedScript.ts:856`; AB `forms.rs:948-1117`]
- **Files**: `DOM.setFileInputFiles {files, objectId | backendNodeId}`. Playwright can also intercept the native chooser with `Page.setInterceptFileChooserDialog` and `Page.fileChooserOpened` (frameId, mode, backendNodeId); agent-browser has no chooser interception. [PW `chromium/crPage.ts:371-380, 1038-1053, 1200-1205`; AB `browser.rs:2924-2966`; CR `Page.pdl:1317, 1330`]
- **Dialogs**: `Page.javascriptDialogOpening` (url, frameId, message, type, hasBrowserHandler, defaultPrompt) then `Page.handleJavaScriptDialog {accept, promptText}`. agent-browser auto-accepts `alert` and `beforeunload` when auto-dialog is on and holds the rest as pending. [CR `Page.pdl:1511`; PW `chromium/crPage.ts:990-1004`; AB `actions.rs:1375-1410, 2917-2945`; `browser.rs:2904-2922`]
- **Downloads**: `Browser.setDownloadBehavior {behavior, browserContextId, downloadPath, eventsEnabled:true}` with `Browser.downloadWillBegin` / `downloadProgress`. `Page.downloadWillBegin` is deprecated. [PW `chromium/crBrowser.ts:120, 289-312, 394-400`; AB `browser.rs:3199-3226`]
- **Popups and new tabs**: Playwright learns of them through auto-attach (`Target.attachedToTarget`, paused at start) and links them by `targetInfo.openerId`; agent-browser uses `Target.setDiscoverTargets` and `Target.targetCreated`. [PW `chromium/crBrowser.ts:199-236`; AB `browser.rs:1171-1178`; `actions.rs:2324-2340`]

---

## 6. Waiting and settling

### Why the URL-pattern wait returned early

- agent-browser `wait --url` polls `location.href` every 100 ms and returns on the first match. It has no link to any navigation event. If the current URL already matches the pattern, it returns before the action's navigation begins. [AB `actions.rs:9831-9846`; `browser.rs:1822-1825`]
- `wait --text` polls `(document.body.innerText || '').includes(text)` through `Runtime.evaluate` every 100 ms. [AB `actions.rs:9848-9859, 9941-9978`]
- `wait --load` reads `document.readyState` first and returns if the state is already reached; otherwise it waits for the next `Page.loadEventFired` or `Page.domContentEventFired`. The same early-return shape applies. [AB `browser.rs:1783-1820, 1979-2034`]
- Its networkidle is its own counter over `Network.requestWillBeSent` / `loadingFinished` / `loadingFailed`, idle after 500 ms. [AB `browser.rs:3230-3301`]
- agent-browser uses none of `Page.lifecycleEvent`, `Page.frameRequestedNavigation`, `Page.frameStartedNavigating`. [grep over AB]
- Playwright's client `waitForURL` has the same property: it returns after `waitForLoadState` if the current URL already matches. [PW `packages/playwright-core/src/client/frame.ts:199-205`]

### What Playwright does instead (the event-based way)

- Every action runs inside a barrier: create it, run the action, do one extra protocol round trip (`Page.enable` on Chromium), then wait for the barrier. [PW `frames.ts:192-207`; `chromium/crPage.ts:386-388`]
- `Page.frameRequestedNavigation` with `disposition === 'currentTab'` arriving while a barrier is open registers that frame on it. [PW `chromium/crPage.ts:496, 782-787`; `frames.ts:219-232`]
- The barrier holds only for top-level frames, and releases on that frame's next navigation outcome: new-document commit (`Page.frameNavigated`), same-document (`Page.navigatedWithinDocument`), abort, or page close. [PW `frames.ts:1877-1922`; `chromium/crPage.ts:495, 499, 772-793`]
- Abort is detected when the pending document's network request fails, or when a `beforeunload` dialog is dismissed. [PW `frames.ts:359-367`; `chromium/crPage.ts:1000`]
- **INFERENCE**: the `Page.enable` round trip exists so that events the renderer emitted during the action are received before the barrier is checked. The code has no comment saying so. A navigation started later by a timer or after a fetch falls outside the barrier.
- Load states come from `Page.setLifecycleEventsEnabled` + `Page.lifecycleEvent`, of which Playwright uses only `load` and `DOMContentLoaded`. [PW `chromium/crPage.ts:575-583, 673-680`]
- Playwright's `networkidle` is its own timer: no tracked request (favicons and eventsource excluded) for 500 ms, across the frame subtree. [PW `frames.ts:387-408, 643-657, 1827-1838`]
- `waitForLoadState` returns at once if the state has already fired. [PW `frames.ts:778-782`]

### The CDP events available (CR `third_party/blink/public/devtools_protocol/domains/Page.pdl`)

| Event | Fired from | Carries | Notes |
| --- | --- | --- | --- |
| `Page.frameRequestedNavigation` (experimental, line 1427) | Renderer, with an explicit flush | frameId, reason, url, disposition | Renderer-initiated only. "Navigation may still be cancelled after the event is issued." |
| `Page.frameStartedNavigating` (experimental, line 1404) | Browser process, at `FrameTreeNode::TakeNavigationRequest()` | frameId, url, loaderId, navigationType | Renderer- and browser-initiated; fired after `frameRequestedNavigation`; may fire more than once; may be cancelled |
| `Page.frameNavigated` (1383) | | frame (with loaderId) | "Frame is now associated with the new loader" |
| `Page.navigatedWithinDocument` (experimental, 1757) | | frameId, url, navigationType fragment / historyApi / other | Same-document |
| `Page.lifecycleEvent` (1530) | Renderer, only when enabled | frameId, loaderId, name, timestamp | Names: init, commit, DOMContentLoaded, load, networkAlmostIdle, networkIdle, paint timings |

- `reason` values: anchorClick, formSubmissionGet, formSubmissionPost, httpHeaderRefresh, initialFrameNavigation, metaTagRefresh, other, pageBlockInterstitial, reload, scriptInitiated. `disposition` values: currentTab, newTab, newWindow, download. [CR `Page.pdl:498-516`]
- `navigationType` on `frameStartedNavigating`: reload, reloadBypassingCache, restore, restoreWithPost, historySameDocument, historyDifferentDocument, sameDocument, differentDocument. [CR `Page.pdl:1404-1423`]
- Emission points. [CR `third_party/blink/renderer/core/inspector/inspector_page_agent.cc:1191-1200, 1241-1260, 596-636`; `content/browser/devtools/protocol/page_handler.cc:700-728, 1173-1193`]
- `frameScheduledNavigation` is deprecated; `frameStartedLoading` / `frameStoppedLoading` are experimental. [CR `Page.pdl:1439, 1452, 1458`]
- Chromium's own `networkIdle` and `networkAlmostIdle` lifecycle events use a 500 ms quiet window with 0 and at most 2 connections. Puppeteer maps `networkidle0` and `networkidle2` onto them and tracks navigation with `frameStartedLoading`, not the two newer events. [CR `third_party/blink/renderer/core/loader/idleness_detector.h:53-58`; PPTR `packages/puppeteer-core/src/cdp/LifecycleWatcher.ts:51, 59-60`; `cdp/FrameManager.ts:193-227`]
- Neither Playwright nor Puppeteer uses `Page.frameStartedNavigating`. [grep over both, excluding protocol type files]
- **UNVERIFIED** by execution: that the `loaderId` on `frameStartedNavigating` equals the one on the later `frameNavigated` and `lifecycleEvent` for the same navigation. The PDL only says the previously committed loaderId does not change for a same-document navigation.

---

## 7. Embeddable JS engines

| | rquickjs (QuickJS-NG) | Boa | deno_core (V8) |
| --- | --- | --- | --- |
| Licence | MIT (binding and engine) | Unlicense OR MIT | MIT (v8 crate MIT, V8 BSD-3) |
| Latest release | 0.15.0, 2026-11-27 (six releases in 2026); QuickJS-NG v0.18.0, 2026-11-01 | 0.22.0, 2026-08-28 (two releases in 2026) | 0.413.0, 2026-10-21 (39 releases in 2026); `v8` crate 158.0.0, 2026-12-02 |
| Async host functions returning promises | Yes: `Async(fn)`, `Promised(fut)`, `Promise::into_future`, `AsyncRuntime::idle()/drive()`, `AsyncContext::async_with` | Yes: `NativeFunction::from_async_fn` (closure must be `Copy`), `JsPromise::from_async_fn`, `JobExecutor::run_jobs_async` | Yes: `#[op2]` on `async fn`, `JsRuntime::run_event_loop`, tokio |
| Memory limit | `set_memory_limit` (documented no-op with the `rust-alloc` / `allocator` features); `set_max_stack_size` | None for the heap (issue #2350 open since 2022); loop-iteration, recursion (512) and stack (10240) limits only | `CreateParams::heap_limits` + near-heap-limit callback; an unhandled breach aborts the process |
| Time limit | `set_interrupt_handler`, polled by the engine every 10,000 ticks, uncatchable; host supplies the deadline | None (issue #3442 open since 2023-10-30) | `IsolateHandle::terminate_execution()` from another thread |
| Size | Engine claims "210 KiB"; `qjs` CLI 2.42 MiB; about 1 MB by a third-party article | CLI 32.24 MiB; about 6 MB plus about 10 MB for Intl by third-party figures | Prebuilt V8 static library 39.78 MiB gzipped |
| Maintenance | Active; used by LLRT | Active on main (2026-11-24); README says "experimental" | `denoland/deno_core` repository is archived; the crate now lives in `denoland/deno` under `libs/core` |
| Threading | Not `Send` without the experimental `parallel` feature | `Context` is `!Send` | `JsRuntime` is `!Send` |
| Build needs | C compiler; bindgen optional | Rust only (C dependencies **UNVERIFIED**) | Downloads prebuilt V8 |

Sources: rquickjs `v0.15.0` (`65683b3`) `core/src/value/function/types.rs:70`, `core/src/value/promise.rs:48, 169, 250`, `core/src/runtime/async.rs:263, 295`, `core/src/context/async.rs:185`, `core/src/runtime/base.rs:121-167`, `README.md:16, 67`, `CHANGELOG.md:222-226`; quickjs-ng `ba8db47` `quickjs.c:550, 8848-8865`. Boa main `2d8a534` `core/engine/src/native_function/mod.rs:196-225`, `core/engine/src/object/builtins/jspromise.rs:300-302`, `core/engine/src/job.rs:795-818`, `core/engine/src/context/mod.rs:119-125`, `core/engine/src/vm/runtime_limits.rs:4-94`. deno `libs/core/runtime/jsruntime.rs:619, 2192, 2321-2390`, `libs/ops/op2/README.md:24-80`. Release dates from the crates.io API. Size article: https://dev.to/ahaoboy/improving-yt-dlp-ejs-with-rust-smaller-and-faster-5cnl. Conformance from test262.fyi: QuickJS-NG 83.5% overall (98.2% language, no Intl), Boa 95.5%, V8 97.7%.

- rquickjs has bound QuickJS-NG, not Bellard's QuickJS, since 0.9.0 (2025-01-29). `async_with!` is deprecated in 0.15.0. [rquickjs `CHANGELOG.md:222-226`; `core/src/context/async.rs:11-16, 70-71`]
- **UNVERIFIED**: each engine's actual contribution to a release binary (nothing was built); maturity of the optional QuickJS backend behind deno's `deno_v8` facade.
- Alternatives seen in passing: the `v8` crate directly; `javy` 8.1.0 (targets Wasm); `quickjs-rusty` 0.15.0.

---

## Things that contradicted what one might expect

1. The Chrome 136 `--user-data-dir` rule also covers `--remote-debugging-pipe`, but the check is compiled in only for Google-Chrome-branded builds; a Chromium build does not enforce it.
2. A pipe-only launch opens no TCP port at all, and Chrome exits when the pipe closes.
3. The pipe has a CBOR mode as well as NUL-delimited JSON.
4. No widely used Rust CDP crate supports the pipe; the only verified Rust pipe transport is a 7-star project. agent-browser uses no CDP crate and mostly untyped `serde_json::Value`.
5. `chromiumoxide_cdp` drags its code generator's dependencies into normal builds, and its protocol pin is about 13 milestones behind stable.
6. Playwright's AI snapshot is not built from the CDP Accessibility domain; it is an injected DOM walk. Its incremental mode (`_snapshotForAI` with `[unchanged]` / `<changed>`) existed in v1.58 and is gone from v1.62 onward.
7. Playwright refs are stored on the DOM element and resolve only against the most recent snapshot; closed shadow roots are documented as unsupported.
8. agent-browser's cursor/onclick scan covers the top document and open shadow roots only, and misses `addEventListener` handlers on elements without a pointer cursor.
9. CDP's `AXNode` has no geometry. `DOMSnapshot` has an `isClickable` flag that covers JS click listeners, and the one driver that fetched it ignored it.
10. browser-use 1.0 deleted the viewport-filtered DOMSnapshot engine it was known for, and its new click sends no `mouseMoved`.
11. No driver examined uses `Input.imeSetComposition`; all send non-ASCII text through `Input.insertText`. The PDL points to an `imeCommitComposition` command that does not exist.
12. agent-browser's click races every mouse command against a dialog event, because an open dialog blocks the input acknowledgement.
13. Playwright's `waitForURL` returns immediately on an already-matching URL, the same shape as the agent-browser behaviour that was measured. Its protection against that comes from the per-action barrier, not from the wait call.
14. Playwright computes `networkidle` itself and ignores Chromium's `networkIdle` lifecycle event; neither Playwright nor Puppeteer uses `Page.frameStartedNavigating`.
15. Stagehand's CDP layer lives in a Chrome extension, resolves refs through XPath, does no hit test, and does not use `DOM.setFileInputFiles`.
16. Boa has neither a heap limit nor a way to interrupt a running script. The `denoland/deno_core` repository is archived. Exceeding a V8 heap limit without a handler aborts the whole process.

## Consolidated list of unverified items

- Whether another same-uid process can reach the pipe fds.
- DOM events produced by `Input.insertText` beyond Playwright's doc statement; behaviour of Hangul input on pages that depend on composition or key events.
- Cost of `getFullAXTree`, `captureSnapshot`, `getContentQuads`, `getNodeForLocation` on large pages.
- Whether Chromium's AX tree covers closed shadow roots; whether a root `getFullAXTree` includes same-process child frames.
- That `frameStartedNavigating.loaderId` matches the later `frameNavigated` loaderId; the purpose of Playwright's `Page.enable` epilogue (inferred).
- chromiumoxide compile time; the M145/M146 milestone mapping (inferred from branch positions); quality of the small type crates; licence effect of `auto_generate_cdp` being GPL-3.0.
- Stagehand dialog handling (grep only) and whether its refs really outlive navigation at runtime.
- Per-engine binary size contribution; Boa's C dependencies; maturity of `deno_v8`'s QuickJS backend.
- All runtime behaviour: nothing in this report was executed.
