## StoneTread fact-finding report for the BrowserToolset design

Repository root: `stonetread`. Every path below is absolute. Line numbers are for HEAD `610235f` (2026-12-03). Most design docs are in Korean; doc quotes below are translated or kept short.

---

### 1. The `Toolset` trait and related types

**Trait**: `stonetread/crates/stonetread-core/src/toolset.rs:343`, `pub trait Toolset: Send + Sync + 'static`
- **`name`** (346): `fn name(&self) -> &str;`. The model sees each tool as `{name}__{tool}`.
- **`account`** (350): `fn account(&self) -> Option<&str> { None }`. The account label. It is written on the call when the call is gated, shown in the question, and compared again before an approved call runs.
- **`account_owner`** (355): `fn account_owner(&self) -> Option<&Author> { None }`. Its doc: "Without `may_answer`, only they may approve its calls."
- **`list_tools`** (363-366): `fn list_tools<'a>(&'a self, start: &'a RunStart) -> BoxFuture<'a, Result<ToolsetListing, ToolsetCallError>>;`
- **`gate`** (370-372): `fn gate(&self, tool: &ToolsetTool, _cx: &ToolContext) -> PermissionDecision`.
  - It is synchronous.
  - It does **not** receive the call arguments, only the `ToolsetTool` and the `ToolContext`.
  - The default asks for approval with the message "Run {toolset}__{tool}?".
- **`call`** (376-380): `fn call<'a>(&'a self, call: ToolsetCall, cx: &'a ToolContext) -> BoxFuture<'a, Result<ToolsetOutput, ToolsetCallError>>;`. Its doc says credentials, the retry after a 401, the call's time limit and a reopened session "all happen in here".
- There is a blanket impl for `Arc<T>` at 383.

**`RunStart`** (the argument to `list_tools`): `stonetread/crates/stonetread-core/src/agent.rs:638-706`. Fields: `scope`, `run_id`, `agent`, `requested_by`, `attempt`.

**Related types in `toolset.rs`**
- **`ToolsetTool`** (19-28): `name`, `description`, `input_schema: Value`, `annotations: ToolAnnotations`, `idempotent: bool`.
  - Built with `ToolsetTool::builder(name)` (33), then `.description()`, `.input_schema()`, `.build()` (104-124).
  - `.annotations(..)` and `.idempotent(bool)` are set on the built value (47-58).
  - The default schema is `{"type":"object","properties":{}}`.
- **`ToolAnnotations`** (129-144): `read_only`, `destructive`, `idempotent`, `open_world`, each `Option<bool>`. The doc marks them "Not trusted".
- **`ToolsetListing`** (183-192): `tools`, `revision: Option<String>`, `stale: bool`.
- **`ToolsetCall`** (222-229): `tool: String` (the bare name), `arguments: Value`.
- **`ToolsetOutput`** (232-239): `content: String` ("already cut to the size limit") and `is_error: bool`.
- **`ToolsetCallError`** (258-271), the error a toolset returns:

  | Variant | Error code |
  | --- | --- |
  | `NotSent(String)` | `TOOLSET_UNAVAILABLE` |
  | `Unauthorized(String)` | `TOOLSET_UNAUTHORIZED` |
  | `ToolChanged(String)` | `TOOLSET_TOOL_CHANGED` |
  | `Unknown(String)` | none; the call becomes `unknown` |

  The message must contain no URL, header or credential (285-286).

**How tools are named**
- `check_toolset_name` (298-330): the toolset name is 1–61 characters of `A-Z a-z 0-9 _ -`, starts with a letter or `_`, contains no `__`, and does not end in `_`.
  - The 61 comes from `MAX_TOOLSET_NAME_LEN = MAX_MODEL_TOOL_NAME_LEN - 3` in `stonetread/crates/stonetread-core/src/limits.rs:42`.
- The full name `{toolset}__{tool}` must pass `is_model_tool_name`: 1–64 characters (`limits.rs:163-171`).
- The engine forms the full name at `stonetread/crates/stonetread-engine/src/assemble.rs:265` and `:885`. `split_toolset_tool` is at `toolset.rs:337`.

**Limits when a listing is read**
- Input schema: at most 64 KiB (`limits.rs:47`) and depth 32 (`limits.rs:52`).
- Description: cut at 16 KiB (`limits.rs:57`).
- A tool that fails these checks is left out with one warning (`assemble.rs:836-910`).
- A full-name clash with another tool fails the run with `TOOL_NAME_CONFLICT` (`stonetread/docs/design/runtime.md:423-424`).
- The names `read_skill` and `read_skill_file` are reserved (`stonetread/crates/stonetread-core/src/tool.rs:680`).

**Registration**
- `AgentBuilder::toolset(impl Toolset)` / `.toolsets(..)` (`agent.rs:415`, `422`). The agent stores `Vec<Arc<dyn Toolset>>` (`agent.rs:61`). `SkillToolset::toolset` is at `agent.rs:250`.
- Agents are assembled per run by `AgentResolver::resolve(&RunStart)` (`agent.rs:711-717`).
- The listing is pinned in the AgentSnapshot for the whole run (`runtime.md:416-418`).
- Toolset arguments are validated against `input_schema` before gating (`stonetread/crates/stonetread-engine/src/tools.rs:583-585`).

**`ToolContext`**: `stonetread/crates/stonetread-core/src/tool.rs:752-755`; its parts are at 792-818.
- **Fields**:
  - `scope: ExecutionScope`, which is `Conversation(ThreadId)` or `Standalone(RunId)` (`stonetread/crates/stonetread-core/src/id.rs:148-155`)
  - `run_id: RunId`
  - `agent: AgentKey`
  - `requested_by: Option<Author>`
  - `approved_by: Option<Author>`
  - `tool_call_id: ToolCallId`
  - `input: Option<Value>`
  - `data: DataMap`
  - `cancel: CancellationToken`
  - `host: Option<Arc<dyn ToolHost>>`
  - `preparation`, which is `#[doc(hidden)]`
- **Accessors** (857-996): `conversation_id()`, `standalone_root()`, `scope()`, `run_id()`, `agent()`, `requested_by()`, `approved_by()`, `tool_call_id()`, `input()`, `data::<T>()`, `try_data::<T>()`, `post_question(Question)`, `is_cancelled()`, `cancelled()`, `emit(ToolEvent)`.

**Which identities a tool call can see**

| Identity | Available? | Where |
| --- | --- | --- |
| Tenant | Not found | grepped "tenant" across `crates/` and the `docs/` subfolders (design, components, examples, demos, reference) |
| Agent instance | Not a framework concept; only `AgentKey` | the test app maps an instance to the key `instance:<id>` (`stonetread/crates/stonetread/tests/app/db.rs:45-64`) |
| Thread | Yes | `scope()` / `conversation_id()` |
| Run | Yes | `run_id()` |
| Tool call id | Yes, generated by the framework | `tool_call_id()`; see `stonetread/docs/examples/operations.md:237-239` |
| User / person | Yes, as `Author { id, name? }` | `requested_by()` and `approved_by()`; `Author` at `id.rs:354-358`; `Author::user(x)` gives `"user:x"` |
| `account_owner` | **Not in `ToolContext`** | only on `Toolset::account_owner()`, on `ToolCall.account_owner` (`tool.rs:203-204`), and on questions |
| Run attempt / retry flag | **Not in `ToolContext`** | the attempt number is only on `RunStart::attempt()` (`agent.rs:703`) |

- During a gate check, `host` is `None` (`tools.rs:308`). There `post_question` returns an error and `emit` is ignored.

**`ToolOutput`**: `tool.rs:261-266`, `pub struct ToolOutput { pub content: String }`. Constructors: `new`, `json`, `From<String>`, `From<&str>`, `From<Value>`.

**Server tools (for comparison)**
- `Tool::builder(name)....function(F)` where `F: Fn(ToolContext, Value) -> Fut` and `Fut: Future<Output = ToolResult<T>>` (`tool.rs:375-392`).
- `.gate(Fn(&Value, &ToolContext) -> PermissionDecision)` (426-432), `.approval()` (441), `.idempotent()` (459).

**`ToolError`**: `stonetread/crates/stonetread-core/src/error.rs:349-419`.
- Kinds: Failed (`new`, `from_error`), Stopped (`stopped`) and Unknown (`unknown`).
- `ToolResult<T> = Result<T, ToolError>` is at line 421.

---

### 2. Tool result handling

**Size cap**
- The default is `pub const DEFAULT_TOOL_RESULT_LIMIT: usize = 128 * 1024;` (`stonetread/crates/stonetread-core/src/policy.rs:24`).
- It is set per agent through `ContextPolicy.tool_result_limit` (`policy.rs:43`).
- Allowed range is 1 KiB to 1 MiB (`limits.rs:83`, `87`). `validate` at `policy.rs:94` checks it when the agent is built.

**Where it is enforced**
- In `Batch::ran`, `tools.rs:464-468`, which calls `limits::tool_result` in `stonetread/crates/stonetread-engine/src/limits.rs:59-74`.
- It applies equally to server-tool and toolset results. It is skipped when the call's status is `Cancelled`.
- Client-tool results use the limit of the run that made the call (`runtime.md:651-652`).

**What happens to an oversized result**
- It is cut at a character boundary and this marker is appended: `"\n[Cut: the result was {total} bytes; only the first {kept} bytes are kept.]"`.
- The full result is kept nowhere (`policy.rs` field doc; `runtime.md:649-653`; `operations.md:428`).
- The call's status stays whatever the tool said.

**MCP-specific cuts**
- `McpToolset` first cuts to 64 KiB (`stonetread/crates/stonetread-mcp/src/render.rs:10`).
- A response over 16 MiB becomes the error result "The call ran, but its result was larger than 16 MiB and could not be read." (`stonetread/crates/stonetread-mcp/src/toolset.rs:906-911`).
- The overall payload maximum is 16 MiB − 1 (`limits.rs:79`).

**Non-text output**
- `ToolOutput` and `ToolsetOutput` carry only a String (plus `is_error`).
- The engine builds the tool's result message itself (`tools.rs:469-480`). The only metadata it adds is a skill fingerprint.
- No file, blob, image or artifact return path was found.
- The separate channel is `ToolEvent::Activity`, whose content is a `JsonObject` (`tool.rs:1016-1023`).

**Is content a plain String everywhere?** Yes for message text and tool results:
- `Message.content: String` (`stonetread/crates/stonetread-core/src/message.rs:99`).
- `ChatMessage` System/User/Assistant/Tool all have `content: String` (`stonetread/crates/stonetread-core/src/model.rs:36-65`).
- `ClientToolResult.content: String` (`stonetread/crates/stonetread-core/src/question.rs:423`).
- The exceptions are `Activity.content: JsonObject` (`message.rs:74`) and `Message.metadata: JsonObject`.

**Dropped non-text input**
- Inbound AG-UI image content parts are dropped (`stonetread/crates/stonetread-agui/src/request.rs:185-187`; `stonetread/docs/design/output.md:19`).
- MCP pictures, sound and binary blocks are replaced by a note (`render.rs:28-30`, `41-45`).

**Blob / artifact store**: not found.
- The table list in `stonetread/docs/design/storage.md:9-21` has no blob table.
- `storage.md:479` says the app manages "메시지 검색, Artifact, 대화에 접속한 사용자 기록" (message search, artifacts, records of users who joined a conversation).

---

### 3. The Runtime app gate

**Signature**: `stonetread/crates/stonetread/src/builder.rs:157-170`
```rust
pub fn gate<F, Fut>(mut self, f: F) -> Self
where F: Fn(ToolCall, ToolContext) -> Fut + Send + Sync + 'static, Fut: Future + Send + 'static, Fut::Output: GateOutput
```
- `GateOutput` is implemented for `PermissionDecision` and for `Result<PermissionDecision, E: Into<GateError>>` (`stonetread/crates/stonetread/src/hooks.rs:7-22`).
- The stored type is `AppGateFn = dyn Fn(ToolCall, ToolContext) -> BoxFuture<'static, Result<PermissionDecision, GateError>>` (`stonetread/crates/stonetread-core/src/gate.rs:253-258`).
- A panicking gate refuses the call (`builder.rs:164-166`).

**What it receives**
- **Yes, it gets the arguments.** `ToolCall` (`tool.rs:186-205`) has:
  - `id`
  - `name` (`toolset__tool` for toolset tools)
  - `arguments: String`, exactly as the model wrote it
  - `runs_on` (Server / Client / Toolset)
  - `toolset`, `account`, `account_owner`
- It is built at `tools.rs:339-344`, together with a `ToolContext` that has no host.
- It is called for every kind of call (`runtime.md:475`).
- For client and framework tools it may only refuse. If it asks instead, the call is denied with "approval cannot be asked for this tool" (`gates.rs:47-49`; `sentences.rs:122`).
- It is not called when the tool's or toolset's own gate already refused (`tools.rs:333-335`).

**Decision type**: `PermissionDecision` (`gate.rs:20-32`), alias `GateDecision` at 35.

| Variant | Meaning |
| --- | --- |
| `Open` | Run the call |
| `Approval(Ask)` | A person must approve first (blocking question) |
| `Input(Ask)` | A person must give input first; the tool reads it with `cx.input()` |
| `Deny(String)` | Refuse; the reason becomes the call's result |

- Builders (142-202): `approval(msg)`, `input(msg, schema)`, `deny(reason)`, `.remember(key)`, `.any_requester()`, `.remember_expires_in(d)`, `.expires_in(d)`.

**What an approval can carry to the human**
- `Ask` (`gate.rs:38-58`): `message: String`, `response_schema: Option<Value>` (input only), `remember: Option<RememberOffer>`, `expires_in: Option<Duration>`.
- The engine adds the following to the stored question (`QuestionBody`, `question.rs:157-193`; `PendingQuestion`, 198-237):
  - tool name and stored `arguments`
  - `requested_by`
  - `toolset`, `account`, `account_owner`
  - `remember`
  - `agent`, `run_id`, `tool_call_id`
  - `kind`, `blocking`, `gates_call`, `expires_at`
- For gate questions `choices` is empty (`stonetread/crates/stonetread-engine/src/questions.rs`, `gate_question`, around 480-530).
- On the wire it goes out as an AG-UI interrupt with `reason` = kind, and `metadata.stonetread` carries `agent, runId, requestedBy, tool, arguments, toolset, account, accountOwner, remember, choices` (`output.md:356-359`).
- **No title, description or arbitrary structured-payload field exists** on `Ask` or `QuestionBody`.

**When both gates ask** (`gates.rs:22-104`)
- The two messages are joined with `"\n"`.
- The remember offer is dropped unless both gates offered the same terms.
- If both ask for input with different schemas, the call is denied.
- `#[tool(approval)]` builds its message automatically, capped at 200 characters (`tool.rs:315-316`, `434-455`).

**`PERMISSION_NOT_CHECKED`**
- Definition: `pub const PERMISSION_NOT_CHECKED: &str = "the permission for this call could not be checked";` (`stonetread/crates/stonetread-engine/src/sentences.rs:119`), re-exported by the facade (`stonetread/crates/stonetread/src/lib.rs:85`).
- It becomes a `Deny` reason when:
  - the app gate errors, panics or times out (`gates.rs:43`; `tools.rs:277-291`, `351`)
  - the tool's own gate panics (`tools.rs:316`, `329`)
  - an offered remember key is invalid (`gates.rs:27-37`)
  - the account label is too long (`tools.rs:300-307`)
  - the preparation fingerprint is missing (`tools.rs:610-615`)
- The call is then `denied`. The model reads "Not allowed: {reason}. A rule refused this call; no person decided it. ..." (`sentences.rs:27-31`), and the run continues.
- `runtime.md:480-484` (translated): if evaluating the policy fails, the call is refused with "the permission could not be checked" and the run continues; it does not end the run with an exception.
- `hook_timeout` has no default (`stonetread/docs/design/api.md:72`).

---

### 4. Approval lifecycle

**The run ends.** Status is `Interrupted` (`stonetread/crates/stonetread-core/src/run.rs:24`) and the outcome is `Outcome::Interrupted(Vec<Interrupt>)` (`run.rs:271`). The decision is made in `tools.rs:536-551`.
- `runtime.md:311-313` (translated): if a gate requires approval or input and no remembered approval matches, the run ends as an interrupt with everything needed already saved; when the answer comes, the agent's next run carries on.
- `stonetread/docs/design/permissions.md:33` (translated): the run that asked ends `Interrupted`; when the answer arrives, the following run executes the call with the stored arguments.

**Call status path**: `awaiting_approval` → `approved` → `running` (`tool.rs:62-89`; `storage.md:210-211`, `223-225`). The move from `approved` to `running` happens once per question.

**Answering**
- `Runtime::answer(&ThreadId, answers, &Author)` / `answer_run(&RunRef, ..)` (`permissions.md:94`), or an AG-UI `resume` through `receive`.
- `may_answer` decides who may answer. The default is the account owner, else the requester (`questions.rs:419-430`; `runtime.md:581-586`).

**How the approved call runs later**
- It runs in a separate continuation run (`continues_run_id`).
  - `runtime.md:335` (translated): only the run that carries on the asking run executes the approved call.
  - `answer()` returns that run's handle (342-343).
- The continuation is queued in the Store, so any worker can start it (`runtime.md:47-66`, `151`).
  - Test: `stonetread/crates/stonetread-engine/tests/loop_takeovers.rs:224`, `an_answer_on_one_engine_is_carried_on_by_the_other`.
- It runs with the stored arguments; the model does not regenerate them (`runtime.md:537-538`).
- It runs as the requester of the original run (`runtime.md:352`).
- If the continuation fails before starting the call, the call becomes `failed` with "Not run: this call was approved, but the run that was to carry it out failed before it started ({code})..." (`runtime.md:337-341`).
- Code: `carry_on` / `carry_approved` in `tools.rs:1296-1429`.

**Re-check before an approved call runs** (`runtime.md:535-562`; `stonetread/crates/stonetread-engine/src/recheck.rs:1-2`). The four checks, in order:
1. The tool is still attached to the agent.
2. Its input schema equals the one in the asking run's AgentSnapshot.
3. The toolset account equals the one shown in the question (else `TOOLSET_ACCOUNT_CHANGED`).
4. The tool's or toolset's gate and the app gate, re-applied to the stored arguments, do not refuse.

- Skill binding is also checked (`recheck.rs`, `scope_changed`).
- A refusal makes the call `denied` (`TOOLSET_UNAVAILABLE` makes it `failed`). The person is not asked again.
- The app gate can read `cx.approved_by()` at this point (`runtime.md:555-556`).

**Remembered approvals (grants)** (`runtime.md:506-533`; `permissions.md:50-64`; `storage.md:243-290`; `gate.rs:60-140`, `226-231`; `stonetread/crates/stonetread-core/src/grant.rs`)
- **Offer**: the gate offers with `.remember(key)`. The answer is once, `Remember::Thread` or `Remember::Always`.
- **Match key**: agent + key + account + requester (or `any_requester`) + scope (this thread, or every thread).
- **Expiry**: `.remember_expires_in(d)`; no default.
- **Storage**: table `st_grants`, written in the same transaction as the answer.
- **Management**: `revoke_grant`, `grants`, and `grant(NewGrant)` for pre-approval.
- **Lookup**: before asking (`tools.rs:656-677`); `running` is written only if the grant is still live.
- **Exclusions**: grants are never used for retry questions, and no remember offer is shown when the run has no requester.

---

### 5. Human input requests

**Before the call (blocking)**
- A gate returns `PermissionDecision::Input(Ask)` and the tool then reads the answer with `cx.input()` (`tool.rs:807`, `933-937`; `runtime.md:488-490`).

**During the call (non-blocking only)**
- The only API is `cx.post_question(Question) -> PostedQuestion { id }` (`tool.rs:965-975`; `ToolHost` at 1043-1053; `stonetread/crates/stonetread-engine/src/tool_host.rs:96-154`).
- The run continues and the answer arrives later as a user message (`stonetread/docs/design/mid-run-input.md:60-66`).
- `runtime.md:326-327`: "기다리지 않는 승인은 없다" (there is no non-waiting approval).
- Question ids have the form `<call>:q<n>` (`id.rs:332`).
- **A blocking interrupt or hand-off raised from inside `call`: not found.** `ToolError` has only Failed, Stopped and Unknown (`error.rs:357-364`), and the engine's `Ran` enum has only Content, Stopped and Unknown (`tools.rs:888-897`).
- MCP server elicitation is unsupported. The model reads "The tool server asked for more input, which this client does not support." (`stonetread/crates/stonetread-mcp/src/toolset.rs:1014-1021`; `stonetread/crates/stonetread-mcp/src/connect.rs:96`).

**Built-in `ask_user`**: a tool the model calls; it can wait or not (`tool.rs:688-747`).

**Interrupt / suspension kinds**
- `QuestionKind` = `Approval`, `Input`, `ClientTool`, `Retry` (`question.rs:20-29`), each with a `blocking` flag.
- AG-UI interrupts are the blocking Approval, Input and Retry questions (`question.rs:4-6`).
- A client-tool call leaves the run `Succeeded` with the call `awaiting_client` (`runtime.md:354-368`).
- `RunStatus` values are listed at `run.rs:18-33`.

---

### 6. Cancellation and timeouts

**Per-call timeout**
- Runtime `tool_timeout(Duration)` (`builder.rs:280-284`); no default (`stonetread/crates/stonetread-engine/src/settings.rs:137`; `api.md:73`).
- Applied in `spawn_call` (`tools.rs:899-917`). When it expires the result is `Ran::Unknown(Some("the tool exceeded its execution timeout"))`, and the unknown-result rules follow.
- `McpToolset` has its own `.timeout(d)`, default 30 s (`stonetread/crates/stonetread-mcp/src/toolset.rs:34`, `194`).

**Cancellation token**
- `ToolContextParts.cancel: CancellationToken` (`tool.rs:811-812`), read with `cx.is_cancelled()` and `cx.cancelled()` (977-987).
- It fires on a stop and when the lease is lost (`tools.rs:1042-1044`).

**When the run is stopped**
- Running tools get one shared 2 s grace from when the stop is seen: `CANCEL_GRACE` (`stonetread/crates/stonetread-engine/src/engine.rs:130`; `runtime.md:73-75`).
- The grace can only be changed under the `testing` feature (`engine.rs:255-260`).
- A tool that returns `ToolError::stopped` ends as `cancelled`. Calls still running after the grace end as `unknown` (`tools.rs:1056-1062`).
- `unknown` calls of a stopped run are final: never retried, never asked about (`runtime.md:96-97`; `tools.rs:1198-1201`).
- `pending`, `awaiting_*` and `approved` calls become `cancelled` (`runtime.md:77-80`).

**When the worker dies**
- The lease is 15 s and renewed every 5 s (`runtime.md:120-121`); another pod takes the run over.
- A call found `running` at takeover becomes `unknown` (`runtime.md:259`, `369`).
- If the lease is lost in-process, tools get the grace and are then dropped; "Nothing of theirs is written" (`tools.rs:1042-1049`).
- On shutdown: `shutdown_timeout` is 20 s, then a stop signal, then 500 ms more (`runtime.md:107`).

**"Outcome unknown"**
- Ways a call ends up unknown: status `ToolCallStatus::Unknown` (`tool.rs:87-88`), a tool returning `ToolError::unknown` (`error.rs:389-398`), or a toolset returning `ToolsetCallError::Unknown`.
- `st_tool_calls.retries` is 0 or 1 (`storage.md:230-233`).
- The rules (`runtime.md:369-408`; `tools.rs:1191-1254`):
  - an `idempotent` tool is retried once automatically;
  - a call let through by an approval or grant gets a retry question (`<call>:retry`);
  - a call the gate opened directly is reported to the model as unknown.
- A re-check runs before any retry.

**Idempotency key**
- The framework provides no key other than `tool_call_id`.
- The docs recommend `format!("{}/{}", cx.scope(), cx.tool_call_id())` (`operations.md:236-249`).
- Ways to declare a tool idempotent: `Tool::idempotent` (`tool.rs:457-462`), `ToolsetTool::idempotent(bool)` (`toolset.rs:52-58`), `McpToolset::idempotent([..])` (`toolset.rs:171`).
- The MCP `idempotentHint` annotation is not trusted (`stonetread/docs/design/skills-and-toolsets.md:96`).

---

### 7. Events

**Emitting**
- `cx.emit(ToolEvent)` (`tool.rs:989-995`).
- `ToolEvent` (1011-1040):
  - `State(Value)`
  - `Activity { message: MessageId, kind, content: JsonObject }`
  - `ActivityPatch { message, kind, patch: Vec<Value> }`
  - `Custom { name, value }`
- The host (`tool_host.rs:156-...`) drops custom events whose name starts with `stonetread.`, with one WARN (60-77). It also drops values too large for the store (80-93).

**AG-UI mapping** (`stonetread/crates/stonetread-agui/src/translate.rs:189-243`)

| `ToolEvent` | AG-UI event |
| --- | --- |
| `State` | `STATE_SNAPSHOT` or `STATE_DELTA` |
| `Activity` | `ACTIVITY_SNAPSHOT` |
| `ActivityPatch` | `ACTIVITY_DELTA` |
| `Custom` | `CUSTOM` |

**Persistence: yes, events are database rows**
- One row per event in `st_events`, with a JSON `payload` (`stonetread/crates/stonetread-store/migrations/0001_init.sql:451-463`; `storage.md:18`, `66`).
- Written in batches every `flush_interval` (default 100 ms) (`runtime.md:213-215`).
- `emit` never waits. Above 10,000 unwritten events per run, events are dropped (`settings.rs:46`; `stonetread/crates/stonetread-engine/src/writer.rs:536-548`; `runtime.md:207-210`).
- Activity messages are stored only at run finish, with their final content (`runtime.md:304-305`). State is also stored at finish (`runtime.md:309-310`).
- Events are pruned 24 h after writing, except those of a running run (`output.md:63-64`).

---

### 8. Existing toolsets that keep state outside the process

**`McpToolset`** (`stonetread/crates/stonetread-mcp/src/toolset.rs:70-81`; `impl Toolset` at 1026-1065)
- **Connections**:
  - It speaks MCP 2026-07-28 over Streamable HTTP, without an MCP session (`skills-and-toolsets.md:100`).
  - Clients and tool lists live in a process-wide registry keyed by URL, fixed headers, account label and a credential fingerprint (`stonetread/crates/stonetread-mcp/src/lib.rs:34-38`; `conn()` at `toolset.rs:396-455`). Idle clients are dropped after 10 min (`stonetread/crates/stonetread-mcp/src/registry.rs:19`).
  - A new `McpToolset` is built per run by the resolver (`toolset.rs:67-68`). A worker that takes a run over uses its own client and asks for credentials again (`runtime.md:418`, `436-437`).
  - A stop cancels the request on the wire (`toolset.rs:520-527`).
- **Identity**:
  - Credentials come from a callback for each listing and each call. `CredentialRequest { agent, requested_by, purpose, refused }` (`stonetread/crates/stonetread-mcp/src/credentials.rs:13-31`); `account_owner` is not passed to it.
  - `.credentials` requires `.account(label)` (`lib.rs:38`).
  - `.account_owner(Author)` (`toolset.rs:150`) flows into `ToolCall.account_owner` and into the question. With no `may_answer`, only that owner may approve (`questions.rs:423-424`).
  - Example: `stonetread/examples/deskhand/src/agents.rs:157-194`.
- **Feature gate**: the `mcp` feature of the `stonetread` facade is not on by default (`stonetread/crates/stonetread/Cargo.toml:13`, `19`).

**`ScriptedToolset`** (`stonetread/crates/stonetread/src/testing/toolset.rs:16-30`): a test double with fixed tools and results and an in-memory record of calls.

**Other test-only toolsets**
- `TestToolset` (`stonetread/crates/stonetread-engine/tests/support/toolset.rs:142`)
- `Echoes` (`stonetread/crates/stonetread/tests/extension_traits.rs:106`)
- Unit-test types `Notion` (`toolset.rs:424`) and `Named` (`agent.rs:914`)

**`SkillToolset`** (`agent.rs:216-279`) is not a `Toolset` implementation; it binds tools and toolsets to a skill's activation.

**Not found**
- Any sandbox, exec or HTTP-tool toolset.
- Any environment / sandbox / workspace / computer abstraction for an agent's own execution environment (grepped sandbox|workspace|environment|computer|container|shell in `crates/`).
- "workspace" appears only as an app-level instruction layer in the test app (`stonetread/crates/stonetread/tests/app/db.rs:76`; `stonetread/docs/examples/memory.md:9`, `24`).

---

### 9. Mentions in `docs/`

Searched `docs/design`, `docs/components`, `docs/examples`, `docs/demos`, `docs/reference`, `docs/README.md` and `README.md`.

**"브라우저 도구" (browser tool) in the docs means a Client Tool run in the user's browser**, not a server-side browser:
- `api.md:23` under "## Runtime"
- `api.md:68` under "### 설정과 기본값"
- `api.md:121` under "## Message, RunHandle, Frame"
- `stonetread/docs/README.md:34` under "## 자주 쓰는 용어"
- `stonetread/docs/components/client-tools.mdx:11` under "# Client Tools"
- `stonetread/docs/examples/client-tools.md:3`, `10`

**Image input**: `output.md:19` under "## 들어오는 것" (line 7) says picture-like content parts are discarded.

**MCP results**: `skills-and-toolsets.md:104` under "### `rmcp` 위에서" says text results are capped at 64 KiB. The picture-dropping itself is in code only (`render.rs:29`: "Pictures and sound are not passed on in the first implementation.").

**Artifact**: `storage.md:479` under "## 조회와 저장의 규칙" (line 456).

**Not found**: computer use, multimodal, screenshot, vision.

---

### 10. Implementation status

**Per-area status**

| # | Area | Status | Evidence |
| --- | --- | --- | --- |
| 1 | Toolset trait and gate | (a) implemented and tested | unit tests `toolset.rs:466-630`; `stonetread/crates/stonetread-engine/tests/loop_gates.rs:206`, `248`, `258`; `extension_traits.rs:106`; 15 MCP test files in `stonetread/crates/stonetread-mcp/tests/`, run against a hand-written raw HTTP server (`support/raw.rs:1-3`) |
| 2 | Tool output cap | (a) | engine `limits.rs` unit test at 114-130; `stonetread/crates/stonetread-engine/tests/loop_limits.rs:229`; `crates/stonetread-engine/tests/limits.rs:122`; `crates/stonetread-mcp/tests/engine_listing_and_results.rs:218` |
| 2 | Non-text tool output | not found in code or docs | — |
| 3 | Runtime app gate | (a) | `stonetread/crates/stonetread/tests/hooks.rs:69-216` (216: `a_gate_that_fails_refuses_the_call_and_the_run_goes_on`); `loop_gates.rs:112`, `146`; unit tests `gates.rs:133-200` |
| 4 | Approval lifecycle, continuation run, re-check | (a) | `crates/stonetread-engine/tests/loop_questions.rs:33`; `loop_recheck.rs:83`, `125`, `143`; `loop_takeovers.rs:224`, `270`; `stop.rs:180`; `crates/stonetread-mcp/tests/engine_approval_and_recheck.rs:34`, `87`, `129` |
| 4 | Remembered grants | (a) | `crates/stonetread-engine/tests/loop_grants.rs:51-319`; `stonetread/crates/stonetread-store/tests/contract/grants.rs` |
| 5 | Gate input request | (a) | `crates/stonetread-engine/tests/loop_answers.rs:94-104`; `loop_recheck.rs:435` |
| 5 | `cx.post_question` | (a) | `crates/stonetread-engine/tests/loop_review.rs:1020`; `loop_questions.rs:164`, `199` |
| 5 | Blocking interrupt from inside `call` | not found in code or docs | — |
| 6 | Cancellation and timeouts | (a) | `loop_limits.rs:290`; `crates/stonetread-engine/tests/stop.rs:73-337`; `crates/stonetread-engine/tests/loop_unknown.rs:157-275`; `loop_takeovers.rs:110`; `crates/stonetread-mcp/tests/failures.rs:127`, `155`, `184` |
| 7 | Events from tools | (a) | `crates/stonetread-engine/tests/loop_failures.rs:927`, `tool_events_reach_the_log_and_the_state_is_kept_by_the_finish` |
| 8 | `McpToolset` | (a), with parts missing and feature-gated off in the facade | pictures/sound not passed (`render.rs:29`); MCP tasks give an `unknown` result (`toolset.rs:903-908`, "tasks는 나중" (tasks later) at `connect.rs:96`); elicitation unsupported |

**TODO markers**: no `todo!`, `unimplemented!`, TODO or FIXME in production code. The only hits are:
- `todo!()` inside macro test fixtures (`stonetread/crates/stonetread-macros/src/expand.rs:1001`, `1035`, `1075`)
- a "TODO" placeholder in Python parity tooling (`stonetread/crates/stonetread-py/tests/support/parity.py:6`, `109-111`)

**What the repository says about status**
- `README.md:1-37` and `docs/README.md` have no status or roadmap section.
- There is no CHANGELOG, ROADMAP or TODO file in the tree.
- `docs/status.md` and `docs/process/implementation-plan.md` existed but were deleted in commit `2f26fdd` (2026-11-21). The last version (`git show 2f26fdd^:docs/status.md`, lines 5-7 and 37-49) says, as of 2026-11-17:
  - steps 0–8 were done (core, store, engine, AG-UI output, facade, MCP);
  - step 9 (Python bindings) had been paused since 2026-11-16;
  - step 10 (Agent Navigator server) had not started.
- Python now has a CI job (`stonetread/.github/workflows/ci.yml:99-182`).
- The latest commit is `8182d92`, "Restore shared skill tools, OpenAI integration, and runtime examples" (2026-12-03).

**Runnable end-to-end example with an approval**
- `stonetread/examples/handbook/src/bin/app-approve-mail.rs:25-80` uses `ScriptedProvider` and `MemoryStore`, so it needs no API keys. It goes through approval, `answer()`, and the continuation run executing the tool.
  - The handbook is a separate Cargo project with its own lockfile. Its binaries are not run in CI except the quickstart programs (`stonetread/docs/scripts/quickstart-runner.mjs:1`).
  - The same approval flow is tested in `stonetread/crates/stonetread/tests/example_tools.rs:45-73` and `333-350`.
- Deskhand has approval tests (`stonetread/examples/deskhand/tests/desk.rs:67`, `75`) and its own CI job (`ci.yml:84-97`).
- Python room-booking has an approval test (`stonetread/examples/room-booking/test_app.py:12`) that runs in CI.

**Model providers**
- Only one implementation: `OpenAiCompatible`, for any OpenAI Chat Completions–compatible service. It has two presets:
  - `openai()`, using `OPENAI_BASE_URL` / `OPENAI_API_KEY`
  - `qwen_cloud()`, using `QWEN_BASE_URL` / `QWEN_API_KEY`
  (`stonetread/crates/stonetread-model-provider/src/lib.rs:1-4`, `27-36`; `openai.rs:18-21`, `220-238`)
- Plus `ScriptedProvider` for tests (`scripted.rs`).
- No other native provider was found. Messages are text-only.

**Publishing**: not published.
- Workspace `version = "0.1.0"`, `license = "UNLICENSED"`, `publish = false` (`stonetread/Cargo.toml:17-22`).
- Internal crates depend on each other by path (`Cargo.toml:26-33`).
- The examples also use path dependencies (`examples/deskhand/Cargo.toml:13`; `examples/handbook/Cargo.toml:11`).
- Repository URL: `https://github.com/nodeul-ai/stonetread`.
