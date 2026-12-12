I read both repos' AGENTS.md, CLAUDE.md and README first. Line numbers refer to the files as they are on disk today: server HEAD 06258db, web HEAD d69ee3e.

# SERVER: agent-navigator

## 1. Crates, StoneTread, ag-ui

**Workspace members.** The workspace is `members = ["crates/*"]` (agent-navigator/Cargo.toml:3). It has two crates.

- **`budeul-core`** (agent-navigator/crates/budeul-core/src/lib.rs, 85 lines)
  - Its description is "Domain model for Budeul: rooms, participants (people and agents) and messages."
  - It depends only on serde, thiserror and uuid.
  - `budeul-server` does not depend on it. Its Cargo.toml (agent-navigator/crates/budeul-server/Cargo.toml:11-26) does not list it, and Cargo.lock:848-856 confirms this.
- **`budeul-server`**: an axum mock API of about 6,000 lines in agent-navigator/crates/budeul-server/src. Its modules:
  - `lib.rs`: router and reads
  - `runs.rs`: AG-UI run and stop
  - `play.rs`: emits events
  - `answer.rs`: who answers, and with which script
  - `scenarios.rs`: YAML script format
  - `changes.rs`: POST /changes
  - `marks.rs`: thread rows and feed side effects
  - `mentions.rs`
  - `fixtures.rs`
  - `openapi.rs`
  - `main.rs`
- **Data and scripts**: 24 YAML scripts in crates/budeul-server/scenarios/ and 23 JSON files in crates/budeul-server/fixtures/.

**StoneTread: not used.**
- CLAUDE.md:3 and README.md:4 say the runtime "is StoneTread".
- No crate depends on it. I searched Cargo.toml, both crate Cargo.toml files and Cargo.lock (no `stonetread` package) and every `.rs` file.
- Agent behaviour comes from hand-written YAML scripts plus regex tables, not from a model.
  - README.md:46-47: "For now `budeul-server` is a mock: it loads fixture JSON once at startup … and it is each thread's AG-UI agent, playing scripted example outputs."
  - The script choice is in answer.rs:152-250. Scripts are played in play.rs:49-79.

**ag-ui versions.**
- Cargo.toml:15: `ag-ui = { version = "1.0.0", default-features = false, features = ["axum", "client", "verify"] }`
- Cargo.toml:19: `ag-ui-a2ui = { version = "1.0.0", default-features = false }`. The server crate adds `features = ["ag-ui"]` (crates/budeul-server/Cargo.toml:13).

**AG-UI events the server emits** (from play.rs and the crate's typed handles):

| Events | Source |
|---|---|
| `RUN_STARTED`, `RUN_FINISHED` | The crate's `Runner` (runs.rs:113-118). `outcome` is `{"type":"success"}`, `{"type":"interrupt","interrupts":[…]}` or `{"type":"cancelled"}` (play.rs:74-78; tests at lib.rs:474, 545, 669). |
| `RUN_ERROR` with `code` | play.rs:276-281, e.g. `{"type":"RUN_ERROR","message":"…","code":"connector_timeout"}` (lib.rs:624-629) |
| `STEP_STARTED` / `STEP_FINISHED` | `ctx.step(name)`, play.rs:251-258 |
| `REASONING_START`, `REASONING_MESSAGE_START/CONTENT/END`, `REASONING_END` | `ctx.reasoning()`, play.rs:207-215 |
| `TEXT_MESSAGE_START/CONTENT/END` | `ctx.assistant_message()`, play.rs:216-228 |
| `TOOL_CALL_START/ARGS/END` | play.rs:406-418. START carries `metadata.title` and an optional `parentMessageId`. |
| `TOOL_CALL_RESULT` | play.rs:236, 426 |
| `ACTIVITY_SNAPSHOT` | activityType `"plan"` (play.rs:290-309) and `"a2ui-surface"` (`SURFACE_ACTIVITY_TYPE`, content is the A2UI operations envelope; play.rs:313-338) |
| `ACTIVITY_DELTA` | JSON-patch ticks of a plan, play.rs:239-250 |
| `SUBAGENT_STARTED` / `SUBAGENT_FINISHED` / `SUBAGENT_ERROR` | play.rs:342-363 |
| `STATE_SNAPSHOT` then `STATE_DELTA` | `ctx.set_state`, play.rs:264-274. The state shape is `{"draft":{"title","body"}}`. |

- **Not emitted:** `CUSTOM`, `RAW`, `MESSAGES_SNAPSHOT`, `THINKING_*` and `*_CHUNK`. A grep of the server src for Custom, Raw and MessagesSnapshot finds nothing.
- **`metadata.author` and `metadata.mentions`.** A `StreamTransformer` (play.rs:82-139) adds `metadata.author` ("instance:<id>") to every TEXT_MESSAGE_START, REASONING_MESSAGE_START, TOOL_CALL_START, TOOL_CALL_RESULT and ACTIVITY_SNAPSHOT. It also adds `metadata.mentions` to text messages.

## 2. Domain model and identifiers

**`budeul-core`**, agent-navigator/crates/budeul-core/src/lib.rs:
- Lines 7-12: `#[serde(tag = "kind", rename_all = "snake_case")] pub enum Participant { Human { id: Uuid, name: String }, Agent { id: Uuid, name: String } }`
- Lines 30-35: `pub struct Room { pub id: Uuid, pub name: String, members: Vec<Participant> }`. `Room::new` uses `Uuid::now_v7()` (line 41).
- Line 47: `pub fn invite(&mut self, participant: Participant) -> Result<(), RoomError>`
- Line 26: `RoomError::AlreadyMember(Uuid)`
- Nothing else is defined there. There is no agent instance, thread, run, message or user type, and the server does not use these types.

**`budeul-server` has no typed domain structs.**
- Every entity is a `serde_json::Value` held in `Fixtures` (fixtures.rs:24-35, "Items stay [`Value`]s").
- The list names and their key fields are in agent-navigator/crates/budeul-server/fixtures/manifest.json:1-23. Examples: `"instances": "id"`, `"threads": "id"`, `"histories": "threadId"`, `"feed": "id"`, `"wallets": "account"`, `"sandboxes": "id"`.

Entity shapes, as stored in fixtures:

| Entity | Shape |
|---|---|
| Agent (agents.json) | `id, workspaceId, name, category, icon, summary, about, uses, publisher, instructions, skills[{id,name,summary}], defaultModelId, connectorKinds[], weeklyInstalls, rankChange` |
| Agent instance (instances.json) | `id, agentId, ownerId, workspaceId, name, modelId, sandboxId, instructions, skills, connectors[{id,kind,account}], isDefault, paused, archived, activity` |
| Room = Thread (threads.json) | `id, projectId, title, participantRefs[], direct, preview, unread, time, unreadMessages?` |
| Project (projects.json) | `id, workspaceId, name, intro, instructions, memory[], artifacts[{id,name,kind,addedBy}], memberRefs[], defaultOf` |
| Message | AG-UI `Message` inside `histories[].messages`. Roles seen: user, assistant, tool, reasoning, activity. |
| User/person (users.json) | `id, photo, name, email, role, phone?, workspaceIds[]` |
| Me (me.json) | `userId:"me", defaultAgentId, communityWorkspaceId, connectorAccounts{"naverpay":"seojun_pay"}, credits, signIn` |

- **Run.** There is no entity. The only record is `pub(crate) type Running = HashMap<String, (RunId, CancellationToken)>;` (runs.rs:22). It keys by thread id and holds one entry per thread. `.insert` replaces the entry (runs.rs:115-116).
- **Answer turn** (answer.rs:26-32): `pub struct Turn { pub author: String, pub script: String, pub vars: Value }`.

**Identifiers.**
- Fixture ids are free-form strings such as `"i-researcher"`, `"t-visual"`, `"p-spring"`, `"ws-budeul"` and `"me"`.
- Participant refs are strings `"user:<id>"` or `"instance:<id>"`. `changes.rs:462-472` validates them.
- AG-UI ids are string newtypes from the crate: `ThreadId`, `RunId`, `MessageId`, `ToolCallId`, `AgentId` and `SubagentRunId`.
  - New ones are minted as run-id prefix plus a counter. The crate's context.rs:498-514 says: "Derived from the run id and a counter rather than a UUID".
- An interrupt id is `format!("{id}-approval")`, where `id` is the tool call id (play.rs:434).
- A feed approval id is `"approval-<interruptId>"` (marks.rs:189-194).

**Who the agent acts for / account owner.**
- `instances[].ownerId` exists. `addConnector` and `removeConnector` apply only when `ownerId == me` (changes.rs:762, 775).
- A connector carries its own `account`. The approval detail names it through the `connector: ${label} 커넥터(${account})` template (scenarios/table.yaml:88; answer.rs:326-331).
- There is no per-request user. "Me" is fixed: `data.me()["userId"]` (changes.rs:521-522; marks.rs:43-45).
- The run initiator is not stored. marks.rs:153-156 (`asked_by`) checks whether the last input message's `metadata.author` equals `user:me`. lib.rs:40-42: "The server takes the one who started a run as watching it".
- The concept appears only in web docs (see question 7's repo). docs/concept.md:90-92 says the instance owner is the User reached through `InstalledAgent`. Rule 1 (133-134) says connectors use the owner's own account. Lines 413-416 are a draft, not implemented: "작업마다 처음 시킨 User를 기록" (record the User who first asked, for each run).

## 3. HTTP API

**Router** (lib.rs:107-138): `.routes(routes!(…))` at 111-117, then `.route("/api/v1/{name}", get(list))` (118) and `.route("/api/v1/{name}/{key}", get(item))` (119).

| Method | Path | Defined at | Notes |
|---|---|---|---|
| GET | `/healthz` | lib.rs:141-152 | `"ok"` |
| GET | `/api/v1/me` | lib.rs:158-166 | |
| GET | `/api/v1/{name}` | lib.rs:169-184 | `?field=value` filters, all must match. `histories` gives 404. |
| GET | `/api/v1/{name}/{key}` | lib.rs:188-193 | |
| GET | `/api/v1/threads/{id}/history` | lib.rs:199-215 | |
| POST | `/api/v1/changes` | changes.rs:54-108 | body is one `Change`; `enum Change` at changes.rs:123 |
| POST | `/api/v1/threads/{id}/runs` | runs.rs:32-126 | |
| POST | `/api/v1/threads/{id}/stop` | runs.rs:132-151 | |
| POST | `/api/v1/reset` | lib.rs:221-232 | |
| GET | `/swagger-ui/` | openapi.rs:25, 98-101 | |
| GET | `/api-docs/openapi.json` | openapi.rs:28 | |
| any other | | lib.rs:131-137 | 404 `{"code":"NOT_FOUND","message":"…"}` |

**Run: `POST /api/v1/threads/{id}/runs`** (runs.rs:76-126)
- Signature: `pub(crate) async fn run(State(app): AppState, Path(id): Path<String>, headers: HeaderMap, AgUiInput(input): AgUiInput) -> Response`
- Request: an AG-UI 1.0 `RunAgentInput` with `threadId, runId, protocolVersion?, parentRunId?, state, messages, tools, context, forwardedProps, resume?` (ag-ui input.rs:24-64). Example at runs.rs:42-53.
  - `threadId` must equal the path `{id}`, otherwise 400 (runs.rs:94-97).
  - `tools[].name` decides whether browser-run tools are handed over (answer.rs:190).
  - `forwardedProps.a2uiAction.userAction` carries A2UI button actions (answer.rs:461-480).
- Response: `text/event-stream`, one `data: {json}\n\n` per event, keep-alive every 15 s (runs.rs:122-125).
  - The `Accept` header is negotiated with `SseResponse::negotiate`. Anything that excludes SSE gets 406 (ag-ui axum/respond.rs:52-63).
- Errors:
  - 400 when the input is not a `RunAgentInput` (ag-ui `INVALID_INPUT`) or names another thread.
  - 404 `no thread {id}`.
- Cancellation: a client that disconnects cancels the run. The `Drop for Record` at runs.rs:365-375 then saves it as stopped.
- History after a run: `{"threadId", "messages", "interrupts", "state"?}` (runs.rs:322-334).

**Stop: `POST /api/v1/threads/{id}/stop`** (runs.rs:143-151)
- The body is ignored. It answers 204 whether or not a run was going, or 404 for an unknown thread.
- It cancels the token. The run then closes what it had open and ends with `RUN_FINISHED` and `outcome {"type":"cancelled"}` on the original stream.

**Resume (no separate endpoint).** A resume is another `POST …/runs` whose `resume` is `[{ "interruptId", "status": "resolved"|"cancelled", "payload"? }]` (ag-ui outcome.rs:263-295). The client also appends a `tool` message for the call. From the test at lib.rs:588-600:
```
messages.push({"id":"answer","role":"tool","toolCallId":<call>,"content":"{\"approved\":true}"});
input["resume"] = [{"interruptId": <id>, "status": "resolved", "payload": {"approved": true}}]
```

**Interrupt shape the server emits** (play.rs:428-442):
- `id` = `"<toolCallId>-approval"`, `reason` = `"tool_call"`, `toolCallId`, and `message` = the call's title.
- `responseSchema` = `{"type":"object","properties":{"approved":{"type":"boolean"}},"required":["approved"]}`
- `metadata` = `{"detail": <text>, "payment"?: {...}}`
- The crate's `Interrupt` also has `expiresAt` and `subagentRunId` (ag-ui outcome.rs:21-58). The server never sets them.
- Fixture interrupts in histories.json have the same shape without `responseSchema`, e.g. `{"id":"int-deploy","reason":"tool_call","toolCallId":"tc-deploy","message":"…","metadata":{"detail":"…"}}`.

**Feed approval item** (marks.rs:160-211):
`{id:"approval-<interruptId>", kind:"approval", by, messageId, interruptId, title, detail, payment?, workspaceId, projectId, threadId, time, unread:true, decided?:"approved"|"declined"}`

**Tool calls.** There is no endpoint. Tool calls exist only as AG-UI events and messages.

## 4. Approvals / human-in-the-loop, end to end (server)

1. **Rule match.** `scenarios/table.yaml:43-53` lists the `guarded` rules (regex → tool and title; `money` and `order` flags). Example: `{ match: 배포, tool: deploy, title: 배포 }`. answer.rs:202 and 224-233 pick the script `"propose"` with vars `rule` and `payment`.
2. **The call.** `scenarios/propose.yaml:9-24` makes a call with `attached: true`, `approval:` (the detail text) and `metadata: { payment: ${payment?} }`. The call has no `result`.
3. **The interrupt.** play.rs:428-442 builds the `Interrupt`. The run ends `RunOutcome::interrupt(interrupts)` (play.rs:74-78). `RUN_FINISHED.outcome = {"type":"interrupt","interrupts":[…]}`.
4. **Saving.** `Record::see` stores the interrupts (runs.rs:252-258). On save, they go into history `interrupts`. Any tool message answering a still-open interrupt is dropped from the history (runs.rs:310-321).
5. **Feed.** The feed gets an approval item only when the run finished (not cancelled or failed), was not a resume, and was asked by "me" (marks.rs:63-76).
6. **Resume.** answer.rs:75-81 switches to `resumed()` (answer.rs:255-295) when `resume` is non-empty.
   - Each entry must match an interrupt that was open before the run. Others are ignored.
   - `approved = status == Resolved && payload.approved == true`.
   - The script played is `paid` (approved order), `approved` or `declined`.
   - The server does not validate `payload` against `responseSchema`. It does not require every open interrupt to be answered.
7. **Decided.** marks.rs:215-240 marks the feed item `decided`.
8. **Failure.** A cancelled, failed or disconnected resume leaves the interrupts open and the feed undecided (runs.rs:153-160; marks.rs:63-66). The same answer can be sent again.

A second, non-approval pause also exists, for tools the client's browser runs (`open_page`, `show_message`):
- The run ends on a call with no result (scenarios/market.yaml, yesterday.yaml, locate.yaml).
- The next run arrives with a `tool` result as the last message and plays `shown` or `opened` (answer.rs:154-174).
- scenarios.rs:21-25: "A call with no `result` stays open, for the browser or a person to answer."

## 5. Persistence, authentication, streaming

**Persistence: in memory only.**
- `struct App { loaded: Fixtures, data: Mutex<Fixtures>, generation: AtomicU64, scenarios, running: Mutex<runs::Running>, step }` (lib.rs:83-91).
- Data is loaded from JSON at startup (fixtures.rs:40-62; main.rs:18-20, `BUDEUL_FIXTURES`). Nothing is written to disk.
- openapi.rs:47: "Nothing is kept: `POST /api/v1/reset`, or a restart, puts everything back as loaded."
- There is no database dependency.

**Authentication: none in the server.**
- The only header read is `Accept` (runs.rs:82-84). Identity is the fixed `me.json` `userId`.
- In deployment, the web image's Caddy puts `basic_auth` in front of everything and proxies `/api/v1/*` to `api:8080` with `header_up -Authorization`. It answers 404 for `/api/v1/reset` (agent-navigator-web/Caddyfile:5-22).
- The server Dockerfile sets `BUDEUL_ADDR=0.0.0.0:8080` (Dockerfile:12).

**Streaming.**
- WebSocket: not found.
- The only SSE is the response body of `POST /api/v1/threads/{id}/runs`.
- There is no GET or subscribe stream and no reconnect or `Last-Event-ID`.
- Other people's messages are not pushed. Web docs/concept.md:404-405 says the path for them is undecided.

## 6. Tools, toolsets, sandboxes, files, browser (server, outside docs/agent-browser/)

- **Docs.** The server's `docs/` holds only `agent-browser/`, so there are no other docs.
- **Tools.** There is no tool registry or toolset code. Tool names exist only as strings in scenario YAML and fixtures. Examples: `web_search`, `read_pages`, `read_artifact`, `generate_image`, `git_diff`, `run_tests`, `pay`, `deploy`, `search_messages`, `show_message`, `open_page`.
- **"browser" in the server** means the web client running budeul's screen tools.
  - table.yaml:24-28 `browser:` picks scripts whose last call is a tool "the browser runs".
  - scenarios.rs:140-141 documents the `browser` field.
  - answer.rs:204-209: "Only a thread that was handed the tool can move the screen".
- **Sandboxes are catalog data only.**
  - fixtures/sandboxes.json defines `lite`, `standard` and `pro`, e.g. `"spec": "2 vCPU · 4 GB"`, `"monthly": 19000`.
  - instances.json has `sandboxId`. changes.rs:357 lets `InstancePatch` set `"sandboxId": Text`.
  - Nothing runs a sandbox.
- **Files and attachments.**
  - There are no upload, download or attachment endpoints.
  - Projects carry `artifacts[{id,name,kind,addedBy}]` metadata only (projects.json).
  - `answer.rs:633-644` `text_of` reads only the text parts of message content.

# WEB: agent-navigator-web

## 7. Stack, layout, verification

**Stack** (package.json:20-48):

| Area | Package and version |
|---|---|
| UI | `react`/`react-dom` 19.3.1, `@ui-sdk/core`/`@ui-sdk/react` 0.1.0-beta.2, `react-markdown` 10.1.0 |
| AG-UI and CopilotKit | `@ag-ui/client` 1.0.2, `@copilotkit/react-core` 1.88.0, `@copilotkit/a2ui-renderer` 1.88.0 |
| Other runtime | `rxjs` 7.8.1, `zod` 3.25.76, `tailwind-merge` |
| Build and tooling | TypeScript 7.0.2, Vite 8.3.8, Tailwind 4.3.5, Biome 2.6.7, Vitest 5.1.0 with jsdom |

- `@ag-ui/core` 1.0.2 comes in transitively (pnpm-lock.yaml:274).
- Node `>=22.12.0` (package.json:7-9); .nvmrc is `26`.
- There is no router library. Routing is custom (src/store/route.ts).

**CopilotKit: yes, headless only.**
- `useAgent` and `useCopilotKit` come from `@copilotkit/react-core/v2/headless` (src/components/thread/conversation.tsx:1, 40-41).
- A `CopilotKitCoreReact` is created by hand (src/store/thread-agents.ts:67). Each thread's agent is registered with `copilotkit.addAgent__unsafe_dev_only({ id: thread.id, agent })` (line 189).
- The context is provided directly as `<CopilotKitContext value={copilot}>` with no CopilotKit provider or runtime (src/store/store.tsx:395-408). Comment there: "No tool runs in the browser, so none is executing."
- Agents are AG-UI `HttpAgent`s that talk to the Rust server directly (src/api/http.ts:56-122).

**State management.**
- React `useReducer` plus context (src/store/store.tsx:119; reducer in src/store/reducer.ts; state shape in src/store/state.ts:37-78).
- One observable "thread session" per thread holds run status and approvals (src/store/thread-session.ts:29-46, 53-218).
- The thread messages live in each AG-UI agent, not in the store (state.ts:36).

**Layout.** README.md:64-113 describes `src/pages`, `src/components/{layout,market,instance,me,thread,home,feed,widget,ui}`, `src/store`, `src/api`, `src/data` (the JS mock server and thread agent), `src/test`, `src/lib` and `src/types.ts`.

**Verification commands.**
- AGENTS.md:14: "Before finishing: `pnpm format && pnpm test && pnpm build`."
- README.md:51-56: `pnpm dev`, `pnpm build` (tsc and vite), `pnpm test` (vitest), `pnpm lint` / `pnpm format` (biome).
- CI (.github/workflows/ci.yml): `pnpm lint`, `pnpm typecheck`, `pnpm test`, `pnpm build`.
- Parity with Rust (README.md:192-201): `node src/data/check.ts http://127.0.0.1:8080/api/v1` against a server started with `BUDEUL_STEP_MS=0`.
- Browser QA (AGENTS.md:11): `cargo run -p budeul-server`, then `pnpm dev`.
- AGENTS.md:7: "Anything an agent must not do alone (send, delete, invite, pay) gets `data-agent-confirm`." This is the UI-SDK agent bridge: `createAgent({ allow: (step) => !step.confirm || approved })` in src/test/agent.ts:8-10. There are 20 uses of `data-agent-confirm` outside tests.

## 8. How run events are consumed and rendered

**Agent creation.** agent-navigator-web/src/api/http.ts:270-284.
- It builds `new ThreadRun({ url: \`${thread}/runs\`, stop: \`${thread}/stop\`, after: () => written, agentId: threadId, threadId, initialMessages: history.messages, initialState: history.state ?? {} })`.
- It then sets `agent.pendingInterrupts = history.interrupts` (line 282).
- `ThreadRun extends HttpAgent` (56-122):
  - It waits for queued changes before fetching (72-84).
  - Late subscribers hear the rest of a run in progress (97-110).
  - `abortRun` POSTs `/stop` (112-121).

**Registration and frontend tools.** src/store/thread-agents.ts:
- `register` is at 103-234.
- The browser-run tools `open_page {path}` and `show_message {threadId, messageId}` are defined with zod at 39-52. They are added with `copilotkit.addTool({... agentId: thread.id, handler})` at 195-233, only for the thread with the default instance (`withAssistant`, 91-101).
- `send` (279-306) adds a user message with `metadata: { author, mentions }` and calls `copilotkit.runAgent({ agent, ...forwardedProps.a2uiAction })`. It does not start a run while `pendingInterrupts.length > 0`.

**Run status and approvals subscriber.** `createThreadSession(agent, resumeRun, onAnswered, canApprove)` (src/store/thread-session.ts:53-58) tracks:
- `pendingTools` via `onToolCallStartEvent` / `onToolCallResultEvent` (85-90)
- `step` via `onStepStartedEvent` (91-92)
- `helpers` via `onSubagentStartedEvent` (93-94)
- `error` via `onRunErrorEvent` / `onRunFailed` (95-96)
- approvals from `onRunFinishedEvent`, where `outcome === "interrupt" ? event.interrupts : []` (97-106)

**Resume call: `answer(id, approved)`** (thread-session.ts:112-207).
- It collects a decision per interrupt and waits until all open interrupts are decided (142-145).
- It checks `isInterruptExpired` (138-141). It builds `buildResumeArray(before.interrupts, responses)` with `{status:"resolved", payload:{approved}}` (154-160).
- It appends a `tool` message `{toolCallId, content: JSON.stringify({approved})}` for each call (161-178).
- It calls `resumeRun(resume, resumeId)` (179), which is `copilotkit.runAgent({ agent, resume, runId })` (thread-agents.ts:127). On failure it rolls back and offers a retry (185-198).
- The feed is updated through `onAnswered` → reducer `"answer"`, which sets `decided` (src/store/reducer.ts:242-251; src/store/store.tsx:206-207).

**Message → block mapping.** src/components/thread/blocks.ts:101-207 turns user, reasoning, activity and assistant (text plus `toolCalls`) messages into a person bubble or an instance "turn".
- Tool part status is `waiting` when an approval is open for the call, otherwise `running`, `done`, `approved`, `rejected` or `stopped` (176-185).
- The approval result is parsed from a tool message `{"approved":bool}` (82-90).
- The title is `toolCall.metadata.title` or the function name (169, 174).

**Rendering.**
- src/components/thread/transcript.tsx:120-196 renders turns. Approval cards go right after the turn whose message made the call (line 160). The run error line is at 188-193.
- src/components/thread/agent-turn.tsx:
  - `ToolCard` (33-65) shows the icon/status label, title, single-line result, args as "name: value · …" and multi-line result in `<pre>`.
  - The work list folds into "작업 과정 N단계" ("N steps of work") once the run ends (234-282).
- src/components/thread/conversation.tsx:36-141 connects `useAgent({ agentId: thread.id, throttleMs: 50 })`, `useApprovalCards` (72), `ApprovalNotice` (122) and stop through `copilotkit.stopAgent({ agent })` (137).

**Approval card.** agent-navigator-web/src/components/thread/approval.tsx.

`type ApprovalProps` (138-150):
```
payment: PaymentSummary | undefined;
interrupt: Interrupt;
requester: string | undefined;   // instance name, from the call's author
stalled: boolean;                // instance paused/archived/out of project → only "거절" (decline)
arrived: boolean;                // pop-in animation
session: ThreadSession;
afterAnswer: () => HTMLElement | null;
```

What the card displays (152-198):
- a header with a shield icon and "`{requester}`의 승인 요청" ("approval request from {requester}") (173-176)
- a title from `interrupt.message ?? "승인이 필요한 작업"` ("work that needs approval") (162, 178)
- optional `PaymentDetails`, a `<dl>` with 판매처 (seller), 수량 (quantity), 총액 (total), 결제 수단 (payment method) and optional 영수증 수신처 (receipt recipient) (123-136; rows from src/lib/payment.ts:29-38)
- the description `interrupt.metadata.detail` when it is a string (163, 180)
- the stalled note (181)
- the `Decide` buttons 거절 (decline) and 승인 (approve) (15-118). Approve carries `data-agent-confirm={confirmation}`, built from name, payment rows and detail (41-47, 108). There is a retry state as well.

What it does not display:
- No other structured details. `payment` is the only structured block.
- `responseSchema` and `expiresAt` are not rendered. docs/concept.md:368-369: "지금 웹은 만료를 그리지 않는다" (the web does not draw expiry now).
- There is no link, screenshot or media slot.

**Feed copy of the card.** src/components/feed/feed-entry.tsx:28-66 (`Approve`) reuses `Decide` and `PaymentDetails` with `approvalFacts` (src/lib/payment.ts:40-46: `title`, `detail`, `payment`).

**Hook and notice.** `useApprovalCards(agent, session, arrived)` (approval.tsx:200-259) anchors each card after the message that made the call. `ApprovalNotice` (261-293) is the "승인 대기" (awaiting approval) bar above the composer.

## 9. Panels and embeds a live view could reuse; custom events, activity and state

**Side panel.** src/components/thread/info-panel.tsx:31-147.
- A 300 px right `<aside id="thread-info-panel">` (line 42) showing participants, the "작성 중인 문서" (document being written) from AG-UI state (118-129) and project memory.
- Toggled in src/pages/thread.tsx:45, 91-99, 114-121 (`draft={(agent.state as ThreadState).draft}` at 118). State flags `infoOpen` and `compactInfoOpen` are at src/store/state.ts:75-76.
- It is hidden while the budeul window is open (pages/thread.tsx:45).

**budeul window.** src/components/layout/assistant-window.tsx:184-235.
- A non-modal Dialog (`modal={false}`, line 201) placed fixed at bottom right, `w-[540px]`, `h-[min(1160px,calc(100dvh-40px))]` (line 223). It hosts `Conversation` (116).
- The main area pads right by 560 px at width breakpoints while it is open (src/app.tsx:43-55, 91-95).

**Not found:**
- split view, "sandbox panel", artifact viewer
- `<iframe>`, `<video>`, `<canvas>`, `srcdoc`
- `WebSocket`, `EventSource`

I grepped src for these. Project Artifacts are a plain list (name, who added it, kind) with no open action (src/pages/project.tsx:213-228). `<img>` appears only in avatar and character art components (src/components/ui/avatar.tsx, agent-art.tsx, assistant-art.tsx, src/components/layout/character-picker.tsx). Markdown links open in a new tab (src/components/thread/markdown.tsx:22-29).

**Activity messages.** blocks.ts:142-151 maps them to parts. agent-turn.tsx renders:
- `plan` as a ticking checklist (79-102)
- `a2ui-surface` inline through the lazy `ThreadSurface` (228-233, 283-290)
- any other `activityType` as its type name plus `JSON.stringify(content)` in a `<pre>` (103-110). The comment says "nothing an agent sends is dropped without a trace".

**A2UI surface renderer.**
- src/components/thread/thread-surface.tsx:13-80 handles parsing, a "홈에 고정" (pin to home) button and an `onAsk` call into `send`.
- src/lib/a2ui.ts:34-54 reads `content.a2ui_operations` and accepts catalog `budeul://catalog/widgets/v1` only (line 13).
- src/components/widget/surface.tsx:1-6 uses `A2UIProvider`, `A2UIRenderer`, `useA2UIActions` and `useA2UIError` from `@copilotkit/a2ui-renderer`. The catalog is built with `createCatalog` (src/components/widget/catalog.tsx:107-144).
- Catalog components: Column, Text, Button, Weather, Table and Calendar (docs/concept.md:320-327).

**State.** Only `ThreadState = { draft?: { title: string; body: string } }` (src/types.ts:136-138), shown in the info panel.

**Steps and subagents.** Rendered as "작업 중 · {step}" ("working · {step}"; agent-turn.tsx:237) and "하위 작업 · {name}" ("sub-task · {name}"; 150-152).

**CUSTOM and RAW events.** No subscriber exists (no `onCustomEvent` or `onRawEvent` in src). docs/concept.md:402: "raw와 custom 이벤트는 정해진 뜻이 없어 그리지 않는다" (raw and custom events have no defined meaning, so they are not drawn).

**`onEvent`.** It is used only to read `event.metadata.author` and track running instances (thread-agents.ts:153-162).

## 10. API base URL and authentication

**Base URL.**
- Hard-coded relative default: `function client(base = "/api/v1")` and `const http = client();` (src/api/http.ts:132, 288).
- There are no env vars (no `import.meta.env` or `VITE_` in src).
- Dev: `proxy: { "/api": \`http://${process.env.BUDEUL_ADDR ?? "127.0.0.1:8080"}\` }` (vite.config.ts:9-11).
- Production: Caddy serves the SPA and `reverse_proxy api:8080` for `/api/v1/*` (Caddyfile:14-18).

**Authentication.**
- There is no auth code in the web app. `fetch(base + path)` and the POSTs send no auth headers and no `credentials` option (http.ts:136, 257-262, 115).
- In production, auth is HTTP Basic at Caddy: `basic_auth { import /etc/caddy/users.caddy }`. The `Authorization` header is stripped before it reaches the API with `header_up -Authorization` (Caddyfile:7-9, 16).
- The image smoke test expects 401 without credentials (.github/workflows/publish-image.yml:100).

**Proposed, not implemented.** docs/proposals/agent-instance-threads/mock-api.openapi.yaml proposes:
- a session cookie `agentn_session` (lines 10-11, 1441-1446)
- per-instance `POST /agent-instances/{agentInstanceId}/threads/{agentThreadId}/runs` (1168)
- `GET …/events` SSE with `Last-Event-ID` (1260)
- a room SSE `GET …/threads/{threadId}/events` (1101)
- `PUT …/approvals/{approvalId}/decision` with `{"decision":"approved"|"declined"}` (1313-1358)

Its design doc (mock-api-design.md:205) defers file upload and download.
