//! Only model decisions are scripted. StoneTread resolves the browser from the
//! run's conversation, discovers its tools and executes every call over HTTP.
use serde_json::json;
use std::{fs, path::Path, time::Duration};
use stonetread::{
    mcp::McpToolset,
    model::{ChatMessage, ModelError, ModelProvider, ModelRequest, ModelStream},
    prelude::*,
    testing::{Reply, ScriptedProvider},
};

const AGENT: &str = "workspace-probe";
const READ_BACK: &str = "Read the result of your previous run.";

struct Browser {
    name: &'static str,
    thread: &'static str,
    port: u16,
    token: String,
}

struct Sessions([Browser; 2]);

impl AgentResolver for Sessions {
    fn resolve<'a>(&'a self, start: &'a RunStart) -> BoxFuture<'a, Result<Agent, ResolveError>> {
        Box::pin(async move {
            let session = self
                .0
                .iter()
                .find(|s| {
                    start.agent().as_str() == AGENT
                        && start
                            .conversation_id()
                            .is_some_and(|id| id.as_str() == s.thread)
                })
                .ok_or_else(|| ResolveError::not_found(start.agent()))?;
            let token = session.token.clone();
            let browser =
                McpToolset::http("browser", format!("http://127.0.0.1:{}/mcp", session.port))
                    .account(session.name)
                    .credentials(move |_| {
                        let token = token.clone();
                        async move { Ok(Some(token)) }
                    })
                    .timeout(Duration::from_secs(60))
                    .gate(|tool, _, _| match tool.name() {
                        "snapshot" | "find" | "act" | "extract" | "request_help" => {
                            PermissionDecision::Open
                        }
                        _ => PermissionDecision::deny("Unexpected tool in browser test"),
                    })
                    .build()?;
            Ok(Agent::builder(AGENT)
                .model(format!("scripted:{}", session.name))
                .toolset(browser)
                .build()?)
        })
    }
}

// Never guess an element number or another workspace's tab. Each browser can
// independently report t1 and e1. The server connection defines their scope.
fn click(page: &str, button: &str, result: &str) -> Result<Reply, &'static str> {
    let label = format!("button \"{button}\"");
    let reference = page
        .lines()
        .find(|line| line.contains(&label))
        .and_then(|line| line.split_once("[ref=e"))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(n, _)| n)
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .ok_or("missing button reference")?;
    Ok(Reply::call(
        "browser__act",
        json!({
            "steps": [{"do": "click", "ref": format!("e{reference}")}],
            "until": {"text": result}
        }),
    ))
}

// Tool replies from earlier runs are context, not evidence for this run.
fn current_turn(request: &ModelRequest) -> Result<(&str, Vec<&str>), &'static str> {
    let (index, input) = request
        .messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, message)| match message {
            ChatMessage::User {
                content,
                framework: None,
            } => Some((index, content.as_str())),
            _ => None,
        })
        .ok_or("missing run request")?;
    let outputs = request.messages[index + 1..]
        .iter()
        .filter_map(|m| match m {
            ChatMessage::Tool {
                content,
                framework: None,
                ..
            } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    Ok((input, outputs))
}

async fn decide(request: &ModelRequest) -> Result<Reply, &'static str> {
    let name = request.model.as_str();
    let mut offered: Vec<_> = request
        .tools
        .iter()
        .filter_map(|t| t.name.strip_prefix("browser__"))
        .collect();
    offered.sort_unstable();
    if name == "erp" {
        if offered
            != [
                "acme_erp_get_order",
                "acme_erp_search_orders",
                "act",
                "extract",
                "find",
                "request_help",
                "snapshot",
            ]
        {
            return Err("workspace plugin tools were not discovered");
        }
        let (_, results) = current_turn(request)?;
        return match results.as_slice() {
            [] => Ok(Reply::call(
                "browser__acme_erp_search_orders",
                json!({"query":"김예시"}),
            )),
            [list] if list.contains("ORD-77") && list.contains("김예시") => {
                let data: serde_json::Value =
                    serde_json::from_str(list).map_err(|_| "expected structured order list")?;
                let id = data["items"][0]["order_id"]
                    .as_str()
                    .ok_or("missing order ID")?;
                Ok(Reply::call(
                    "browser__acme_erp_get_order",
                    json!({"order_id":id}),
                ))
            }
            [_, detail] if detail.contains("ORD-77") && detail.contains("12800") => {
                Ok(Reply::text("Verified order"))
            }
            _ => Err("wrong or missing structured order result"),
        };
    }
    if offered != ["act", "extract", "find", "request_help", "snapshot"] {
        return Err("unexpected tool listing");
    }
    let (input, outputs) = current_turn(request)?;
    let joined = format!("Joined {name}");
    let finished = format!("Advanced {name}");
    let extract = || Reply::call("browser__extract", json!({"what": "text"}));
    if input.contains(READ_BACK) {
        return match outputs.as_slice() {
            [] => Ok(extract()),
            [text] if text.contains("[extract] text") && text.contains(&finished) => {
                Ok(Reply::text("Reused beta"))
            }
            _ => Err("the next run lost its workspace"),
        };
    }

    let rest = match outputs.as_slice() {
        [] => return Ok(Reply::call("browser__snapshot", json!({}))),
        [page] if page.contains(&format!("Thread {name}")) => {
            return Ok(Reply::call(
                "browser__find",
                json!({"role": "button", "text": "Join"}),
            ));
        }
        [_, found] => return click(found, "Join", &joined),
        [_, _, action, rest @ ..]
            if action.contains("[act] 1 of 1 steps ok") && action.contains(&joined) =>
        {
            rest
        }
        _ => return Err("wrong workspace or rendezvous did not complete"),
    };

    // Advance is the same DOM node throughout. Alpha's handoff must expire
    // the reference from its first snapshot while beta's stays usable.
    let after_click = match (name, rest) {
        ("alpha", []) => {
            return Ok(Reply::call(
                "browser__request_help",
                json!({
                    "reason": "other", "message": "대화 A의 결과를 확인한 뒤 제어권을 돌려주세요."
                }),
            ));
        }
        ("alpha", [help]) if help.contains("handed the browser back") => {
            return click(outputs[0], "Advance", &finished);
        }
        ("alpha", [_, stale]) if stale.contains("stale_ref") => {
            return Ok(Reply::call("browser__snapshot", json!({})));
        }
        ("alpha", [_, _, page]) if page.contains(&joined) => {
            return click(page, "Advance", &finished);
        }
        ("beta", []) => {
            while !Path::new("alpha-held").is_file() {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            return click(outputs[0], "Advance", &finished);
        }
        ("alpha", [_, _, _, tail @ ..]) | ("beta", tail) => tail,
        _ => return Err("handoff or stale-reference check failed"),
    };
    match after_click {
        [action] if action.contains("[act] 1 of 1 steps ok") && action.contains(&finished) => {
            Ok(extract())
        }
        [_, text] if text.contains("[extract] text") && text.contains(&finished) => {
            Ok(Reply::text(finished))
        }
        _ => Err("the expected result did not reach the thread"),
    }
}

struct Scenario;

impl ModelProvider for Scenario {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn stream(&self, request: ModelRequest) -> BoxFuture<'_, Result<ModelStream, ModelError>> {
        Box::pin(async move {
            let reply = decide(&request).await.map_err(|why| {
                eprintln!("{}: {why}", request.model);
                ModelError::Config(why.into())
            })?;
            ScriptedProvider::new().then(reply).stream(request).await
        })
    }
}

async fn exercise(runtime: &Runtime) -> stonetread::Result<()> {
    let start = |thread| {
        runtime.run(RunRequest::new(thread, AGENT).message(Message::user(
            "Join the other page, then finish your own task.",
        )))
    };
    let (alpha, beta) = tokio::try_join!(start("thread-a"), start("thread-b"))?;
    assert_ne!(alpha.conversation_id(), beta.conversation_id());
    assert_ne!(alpha.run_id, beta.run_id);
    println!(
        "One StoneTread runtime with thread-a run {}, thread-b run {}",
        alpha.run_id.as_str(),
        beta.run_id.as_str()
    );

    let b = beta.wait().await?;
    assert!(
        b.outcome == Outcome::Succeeded && b.text() == "Advanced beta",
        "beta failed"
    );
    fs::write("beta-done", b"").expect("signal beta completion");
    println!("Beta finished with its original reference while alpha was under human control");
    let a = alpha.wait().await?;
    assert!(
        a.outcome == Outcome::Succeeded && a.text() == "Advanced alpha",
        "alpha failed"
    );
    println!("Alpha rejected its old reference and completed from a fresh snapshot after handback");

    let again = runtime
        .run(RunRequest::new("thread-b", AGENT).message(Message::user(READ_BACK)))
        .await?;
    assert_eq!(again.conversation_id(), beta.conversation_id());
    assert_ne!(again.run_id, beta.run_id);
    let result = again.wait().await?;
    assert!(
        result.outcome == Outcome::Succeeded && result.text() == "Reused beta",
        "beta readback failed"
    );
    println!(
        "New thread-b run {} read the original workspace result",
        again.run_id.as_str()
    );
    Ok(())
}

async fn erp(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let token = fs::read_to_string("mcp-token")?.trim().to_owned();
    let tools = McpToolset::http("browser", format!("http://127.0.0.1:{port}/mcp"))
        .account("erp")
        .credentials(move |_| {
            let token = token.clone();
            async move { Ok(Some(token)) }
        })
        .timeout(Duration::from_secs(45))
        .gate(|tool, _, _| match tool.name() {
            "acme_erp_search_orders" | "acme_erp_get_order" => PermissionDecision::Open,
            _ => PermissionDecision::deny("Only ERP calls are permitted in this test"),
        })
        .build()?;
    let agent = Agent::builder(AGENT)
        .model("scripted:erp")
        .toolset(tools)
        .build()?;
    let runtime = Runtime::builder()
        .store(MemoryStore::new())
        .agent(agent)
        .model_provider(Scenario)
        .build()
        .await?;
    let result = runtime
        .run(
            RunRequest::new("erp-test", AGENT)
                .message(Message::user("Find the order and verify the amount.")),
        )
        .await?
        .wait()
        .await?;
    runtime.shutdown().await;
    assert!(
        result.outcome == Outcome::Succeeded && result.text() == "Verified order",
        "ERP plugin test failed"
    );
    println!(
        "PASS StoneTread discovered both dynamic tools and chained the returned order ID into a verified detail"
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--erp") {
        return erp(std::env::args()
            .nth(2)
            .ok_or("expected ERP port")?
            .parse()?)
        .await;
    }
    let mut ports = std::env::args().skip(1);
    let mut bind = |name, thread| -> Result<Browser, Box<dyn std::error::Error>> {
        Ok(Browser {
            name,
            thread,
            port: ports.next().ok_or("expected two loopback ports")?.parse()?,
            token: fs::read_to_string(format!("{name}.token"))?
                .trim()
                .to_owned(),
        })
    };
    let sessions = Sessions([bind("alpha", "thread-a")?, bind("beta", "thread-b")?]);
    let runtime = Runtime::builder()
        .store(MemoryStore::new())
        .agent_resolver(sessions)
        .model_provider(Scenario)
        .max_concurrent_runs(2)
        .build()
        .await?;
    let result = tokio::time::timeout(Duration::from_secs(90), Box::pin(exercise(&runtime))).await;
    runtime.shutdown().await;
    result??;
    Ok(())
}
