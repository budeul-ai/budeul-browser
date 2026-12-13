//! `budeul-browser mcp` started the way an agent's MCP client starts it: `podman exec -i` as
//! nobody. It serves the tools through `agent.sock`, passes the daemon's refusals on as tool
//! errors, and stops a call in the daemon when the client cancels it or goes away.

use std::process::Stdio;
use std::time::{Duration, Instant};

use nb_api::ToolName;
use nb_e2e::Session;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::{AGENT_USER, container};

/// Longer than any call made here takes.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Lines<BufReader<ChildStdout>>,
}

impl Mcp {
    /// Starts the server and does the legacy handshake, as Claude Code does with a server that
    /// does not know its own era.
    async fn start() -> Self {
        let mut child = Command::new("podman")
            .args(["exec", "-i", "--user", AGENT_USER, &container()])
            .args(["budeul-browser", "mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap_or_else(|error| panic!("cannot run podman: {error}"));
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let mut mcp = Self {
            child,
            stdin,
            stdout,
        };
        let init = mcp
            .ask(
                json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "nb-e2e", "version": "1"}
                }}),
            )
            .await;
        assert_eq!(init["result"]["protocolVersion"], "2025-11-25", "{init}");
        mcp.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        mcp
    }

    async fn send(&mut self, message: Value) {
        let mut line = message.to_string();
        line.push('\n');
        self.stdin
            .as_mut()
            .expect("stdin is open")
            .write_all(line.as_bytes())
            .await
            .unwrap_or_else(|error| panic!("cannot write to the MCP server: {error}"));
    }

    async fn receive(&mut self) -> Value {
        let line = tokio::time::timeout(ANSWER_LIMIT, self.stdout.next_line())
            .await
            .unwrap_or_else(|_| panic!("no answer within {ANSWER_LIMIT:?}"))
            .unwrap_or_else(|error| panic!("cannot read from the MCP server: {error}"))
            .expect("the MCP server stopped");
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("not JSON ({error}): {line}"))
    }

    async fn ask(&mut self, message: Value) -> Value {
        self.send(message).await;
        self.receive().await
    }

    fn tools_call(id: u64, tool: ToolName, arguments: &Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool.as_str(), "arguments": arguments}})
    }

    /// One `tools/call` and its result.
    async fn call(&mut self, id: u64, tool: ToolName, arguments: &Value) -> Value {
        let answer = self.ask(Self::tools_call(id, tool, arguments)).await;
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"].clone()
    }
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text item: {result}"))
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn mcp_as_nobody_serves_the_tools_and_passes_refusals_on_as_tool_errors() {
    let _s = Session::open("/guard/search.html").await;
    let mut mcp = Mcp::start().await;
    let list = mcp
        .ask(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    let mut names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tool list: {list}"))
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    names.sort_unstable();
    let mut tools: Vec<&str> = ToolName::ALL.iter().map(|tool| tool.as_str()).collect();
    tools.sort_unstable();
    assert_eq!(names, tools);

    let shot = mcp.call(2, ToolName::Snapshot, &json!({})).await;
    assert_eq!(shot["isError"], false, "{shot}");
    assert!(text(&shot).contains("/guard/search.html"), "{shot}");
    // The daemon's 400 and a failed step both come back as tool errors with its text.
    let invalid = mcp.call(3, ToolName::Act, &json!({"steps": []})).await;
    assert_eq!(invalid["isError"], true, "{invalid}");
    assert!(text(&invalid).starts_with("invalid_argument"), "{invalid}");
    let failed = mcp
        .call(
            4,
            ToolName::Act,
            &json!({"steps": [{"do": "click", "ref": "e999999"}]}),
        )
        .await;
    assert_eq!(failed["isError"], true, "{failed}");
    assert!(text(&failed).contains("unknown_ref"), "{failed}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn cancelling_an_mcp_call_or_closing_stdin_stops_it_in_the_daemon() {
    let s = Session::open("/guard/search.html").await;
    let more = s.ref_of("button", "더보기").await;
    // Clicks 더보기 (5 more items) once the wait is over.
    let later = |ms: u64| json!({"steps": [{"do": "wait", "ms": ms}, {"do": "click", "ref": more}], "observe": "none"});
    let mut mcp = Mcp::start().await;
    let done = mcp.call(1, ToolName::Act, &later(1_000)).await;
    assert_eq!(done["isError"], false, "{done}");
    s.sees("추천 상품 10개 표시 중").await;

    // Cancelled during its wait, the call never clicks and is never answered.
    mcp.send(Mcp::tools_call(2, ToolName::Act, &later(3_000)))
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    mcp.send(
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": 2, "reason": "e2e"}}),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    s.lacks("추천 상품 15개 표시 중").await;
    let ping = mcp
        .ask(json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}))
        .await;
    assert_eq!(ping["id"], 3, "the cancelled call was answered: {ping}");

    // Closing stdin during a call: the server exits at once, and the call never clicks.
    mcp.send(Mcp::tools_call(4, ToolName::Act, &later(6_000)))
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let closed = Instant::now();
    drop(mcp.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(10), mcp.child.wait())
        .await
        .expect("the MCP server exits after stdin closes")
        .unwrap_or_else(|error| panic!("podman exec: {error}"));
    let took = closed.elapsed();
    assert!(status.success(), "{status}");
    assert!(
        took < Duration::from_secs(3),
        "{took:?}: the server waited for the call (5 s left) instead of cancelling it"
    );
    tokio::time::sleep(Duration::from_secs(6)).await;
    s.lacks("추천 상품 15개 표시 중").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn external_mcp_client_changes_the_tab_opened_by_the_in_container_cli() {
    let _session = Session::open("/").await;
    let opened = crate::exec(
        Some(AGENT_USER),
        &[
            "budeul-browser",
            "act",
            "goto",
            &nb_e2e::a("/guard/search.html"),
        ],
    )
    .await;
    assert!(
        opened.status.success(),
        "in-container CLI could not open the fixture"
    );
    let probe = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/e2e/probes/mcp_http.py");
    let client = Command::new("python3")
        .args(["-I", probe])
        .output()
        .await
        .expect("Python MCP client");
    assert!(
        client.status.success(),
        "{}",
        String::from_utf8_lossy(&client.stderr)
    );
    let extracted = crate::exec(Some(AGENT_USER), &["budeul-browser", "extract", "text"]).await;
    assert!(
        extracted.status.success()
            && String::from_utf8_lossy(&extracted.stdout).contains("추천 상품 10개 표시 중"),
        "CLI did not see the external MCP client's mutation: {}",
        String::from_utf8_lossy(&extracted.stdout)
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn named_actions_in_mcp_resolve_each_step_after_the_previous_one() {
    let s = Session::open("/forms/selects.html").await;
    let mut mcp = Mcp::start().await;
    let list = mcp
        .ask(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .await;
    let act = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "act")
        .expect("act");
    let steps = act["inputSchema"]["properties"]["steps"]["items"]["anyOf"]
        .as_array()
        .expect("step schemas");
    let click = steps
        .iter()
        .find(|step| step["properties"]["do"]["const"] == "click")
        .expect("click");
    for key in ["name", "role", "ref"] {
        assert_eq!(click["properties"][key]["type"], "string");
    }
    let response = mcp
        .call(
            2,
            ToolName::Act,
            &json!({"steps":[
                {"do":"select","role":"combobox","name":"배송 방법","option":"새벽 배송"},
                {"do":"hover","role":"button","name":"카테고리"},
                {"do":"click","role":"link","name":"가전"}
            ]}),
        )
        .await;
    assert_eq!(response["isError"], false, "{}", text(&response));
    s.sees("카테고리: 가전").await;
    s.sees("배송비: 4,000원").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn named_actions_in_cli_work_inside_a_cross_site_frame() {
    let s = Session::open("/frames/frame-cross-origin.html").await;
    for step in [
        &[
            "fill",
            "--role",
            "textbox",
            "--name",
            "프레임 X1 입력",
            "교차",
        ][..],
        &["click", "--name", "프레임   X1 버튼", "--role", "button"],
    ] {
        let out = crate::exec(
            Some(AGENT_USER),
            &[&["budeul-browser", "act"][..], step].concat(),
        )
        .await;
        assert!(
            out.status.success(),
            "stdout {} stderr {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    s.sees("프레임 X1 버튼을 눌렀습니다: \"교차\"").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn named_actions_never_guess_or_use_a_partial_match() {
    use nb_api::ErrorCode;
    let s = Session::open("/outline/unnamed.html").await;
    let ambiguous = s
        .steps(json!([
            {"do":"click","role":"button","name":"전체 보기"},
            {"do":"click","role":"button","name":"입력 확인"}
        ]))
        .await;
    ambiguous.failed(ErrorCode::AmbiguousTarget);
    assert_eq!(
        ambiguous.data().steps[1].status,
        nb_api::tools::StepStatus::NotRun
    );
    let candidates = s.named(Some("button"), "전체 보기").await;
    assert_eq!(candidates.len(), 2);
    for candidate in &candidates {
        assert!(
            ambiguous.data().steps[0]
                .error
                .as_ref()
                .unwrap()
                .message
                .contains(&candidate.target.to_string())
        );
    }
    for (role, name) in [("button", "전체"), ("link", "전체 보기")] {
        s.steps(json!([{"do":"click","role":role,"name":name}]))
            .await
            .failed(ErrorCode::NotFound);
    }
    s.lacks("전체 보기: 이벤트").await;
    s.lacks("전체 보기: 공지사항").await;
    s.run(json!([{"do":"click","ref":candidates[1].target}]))
        .await;
    s.sees("전체 보기: 이벤트").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn named_actions_preserve_input_protection_and_approval() {
    use nb_api::{ErrorCode, control::PreflightVerdict};
    let s = Session::open("/secrets/secrets.html").await;
    let attempt = s
        .steps(
            json!([{"do":"fill","role":"textbox","name":"비밀번호","text":"private-value-9982"}]),
        )
        .await;
    attempt.failed(ErrorCode::SecretField);
    assert!(!attempt.raw.to_string().contains("private-value-9982"));
    s.goto("/guard/shop/checkout.html").await;
    s.run(json!([{"do":"check","role":"checkbox","name":"주문 내용을 확인했으며 결제에 동의합니다 (필수)"}])).await;
    let steps = json!([{"do":"click","role":"button","name":"결제하기"}]);
    let id = nb_cli::reply::new_call_id("role").expect("id");
    let plan = nb_e2e::control::preflight(&id, &json!({"steps":steps}))
        .await
        .expect("plan");
    assert_eq!(plan.steps[0].verdict, PreflightVerdict::ApprovalRequired);
    s.steps(steps).await.failed(ErrorCode::ApprovalRequired);
    s.lacks("결제가 완료되었습니다").await;
}

async fn visual_id(client: &mut Mcp, id: u64) -> String {
    let view = client
        .call(id, ToolName::Snapshot, &json!({"visual":true}))
        .await;
    assert_eq!(view["isError"], false, "{}", text(&view));
    assert_eq!(view["content"][1]["mimeType"], "image/jpeg");
    assert!(
        view["content"][1]["data"]
            .as_str()
            .expect("image data")
            .starts_with("/9j/")
    );
    text(&view)
        .split_once("[visual] ")
        .expect("visual metadata")
        .1
        .split_whitespace()
        .next()
        .expect("snapshot id")
        .into()
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn media_visual_input_is_guarded_and_a_snapshot_is_not_reused() {
    let s = Session::open("/forms/visual.html").await;
    let mut client = Mcp::start().await;
    let id = visual_id(&mut client, 1).await;
    let args = json!({"steps":[{"do":"pointer","snapshot_id":id,"x":70,"y":45}]});
    let answer = client.call(2, ToolName::Act, &args).await;
    assert_eq!(answer["isError"], false, "{}", text(&answer));
    s.sees("버튼 확인 완료").await;
    let stale = client.call(3, ToolName::Act, &args).await;
    assert!(text(&stale).contains("page_changed"), "{}", text(&stale));
    let id = visual_id(&mut client, 4).await;
    s.run(json!([{"do":"pointer","snapshot_id":id,"x":40,"y":150,"to":[200,180]}]))
        .await;
    s.sees("드래그 완료").await;
    let id = visual_id(&mut client, 5).await;
    s.steps(json!([{"do":"pointer","snapshot_id":id,"x":300,"y":40}]))
        .await
        .failed(nb_api::ErrorCode::ApprovalRequired);
    s.lacks("잘못된 클릭").await;
    s.goto("/secrets/secrets.html").await;
    let response = client
        .call(6, ToolName::Snapshot, &json!({"visual":true}))
        .await;
    assert_eq!(response["isError"], true);
    assert_eq!(response["content"].as_array().expect("error only").len(), 1);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn media_upload_keeps_bytes_out_of_approval_and_downloads_are_resources() {
    let s = Session::open("/forms/files.html").await;
    let mut client = Mcp::start().await;
    let target = s.named(None, "증빙 서류 첨부").await[0].target;
    let upload =
        json!([{"do":"upload","ref":target,"filename":"sample.txt","content_base64":"YWJjZA=="}]);
    let stopped = s.steps(upload.clone()).await;
    stopped.failed(nb_api::ErrorCode::ApprovalRequired);
    assert!(!stopped.raw.to_string().contains("YWJjZA=="));
    let facts = stopped.data().steps[0].approval.as_ref().unwrap();
    assert_eq!(
        facts.facts.category,
        Some(nb_api::control::GuardCategory::FileTransfer)
    );
    let approved = nb_e2e::control::approve(facts.facts.approval_id.unwrap(), "e2e", None)
        .await
        .unwrap();
    let answer = client
        .call(
            10,
            ToolName::Act,
            &json!({"steps":upload,"approval":approved.token}),
        )
        .await;
    assert_eq!(answer["isError"], false, "{}", text(&answer));
    s.sees("sample.txt (4 bytes)").await;
    let link = s.ref_of("link", "주문내역 내려받기 (CSV)").await;
    let click = json!([{"do":"click","ref":link}]);
    let stopped = s.steps(click.clone()).await;
    stopped.failed(nb_api::ErrorCode::ApprovalRequired);
    let facts = stopped.data().steps[0].approval.as_ref().unwrap();
    let approved = nb_e2e::control::approve(facts.facts.approval_id.unwrap(), "e2e", None)
        .await
        .unwrap();
    s.act(json!({"steps":click,"approval":approved.token}))
        .await
        .ok();
    let list = client
        .call(11, ToolName::Extract, &json!({"what":"downloads"}))
        .await;
    let id = text(&list)
        .lines()
        .find(|line| line.contains("orders"))
        .unwrap_or_else(|| panic!("{}", text(&list)))
        .split_whitespace()
        .next()
        .unwrap();
    let result = client
        .call(
            12,
            ToolName::Extract,
            &json!({"what":"downloads","file_id":id}),
        )
        .await;
    assert_eq!(
        result["content"][1]["type"],
        "resource",
        "{}",
        text(&result)
    );
    assert!(
        result["content"][1]["resource"]["blob"]
            .as_str()
            .is_some_and(|bytes| bytes.len() > 8)
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn media_cli_saves_new_files_and_refuses_to_replace_them() {
    let _s = Session::open("/forms/visual.html").await;
    let cmd = [
        "budeul-browser",
        "snapshot",
        "--visual",
        "--save",
        "/tmp/visual-qa.jpg",
    ];
    let output = crate::exec(Some(AGENT_USER), &cmd).await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    let id = text
        .split_once("[visual] ")
        .expect("visual metadata")
        .1
        .split_whitespace()
        .next()
        .expect("snapshot id");
    let click = crate::exec(
        Some(AGENT_USER),
        &["budeul-browser", "act", "pointer", id, "55", "40"],
    )
    .await;
    assert!(
        click.status.success(),
        "{}",
        String::from_utf8_lossy(&click.stdout)
    );
    assert!(String::from_utf8_lossy(&click.stdout).contains("버튼 확인 완료"));
    let again = crate::exec(Some(AGENT_USER), &cmd).await;
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("cannot create"));
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn media_approval_cannot_be_reused_for_another_file() {
    let s = Session::open("/forms/files.html").await;
    let target = s.named(None, "증빙 서류 첨부").await[0].target;
    let mut steps =
        json!([{"do":"upload","ref":target,"filename":"same.txt","content_base64":"YWJjZA=="}]);
    let stopped = s.steps(steps.clone()).await;
    stopped.failed(nb_api::ErrorCode::ApprovalRequired);
    let facts = stopped.data().steps[0]
        .approval
        .as_ref()
        .expect("approval facts");
    let approved = nb_e2e::control::approve(facts.facts.approval_id.expect("id"), "e2e", None)
        .await
        .expect("approval");
    steps[0]["content_base64"] = json!("dGVzdA==");
    let result = s
        .act(json!({"steps":steps,"approval":approved.token}))
        .await;
    result.failed(nb_api::ErrorCode::PageChanged);
    assert!(!result.raw.to_string().contains("dGVzdA=="));
    s.sees("선택한 파일 없음").await;
}
