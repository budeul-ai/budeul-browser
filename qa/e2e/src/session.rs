//! One test's turn with the browser: a single tab on a known page, and helpers that call the
//! tools with the agent token.

use std::time::{Duration, Instant};

use nb_api::control::{ControlState, GuardedStep};
use nb_api::tools::{
    ActData, ExtractData, FindData, FindMatch, MAX_FIND_LIMIT, MAX_MAX_CHARS, MIN_MAX_CHARS,
    SnapshotData,
};
use nb_api::{CallId, ErrorCode, Ref, TabId, ToolName};
use nb_cli::client::Answer;
use nb_cli::reply::new_call_id;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};

use crate::control;
use crate::env::{a, env};
use crate::reply::Reply;

/// Tests share one browser, so they take turns even when the test runner uses threads.
static TURN: Mutex<()> = Mutex::const_new(());

/// How long `lacks` gives text still on its way before it looks.
const LATE_TEXT: u32 = 1_000;

/// How long `page_when` reads a page for what it waits for.
const PAGE_WAIT: Duration = Duration::from_secs(10);

/// The most tabs a daemon keeps (`NODEUL_BROWSER_TAB_LIMIT` is at most 64). `reset` gives up
/// after three tool calls per tab: answer a dialog, close, and one to spare.
const MOST_TABS: usize = 64;

pub struct Session {
    _turn: MutexGuard<'static, ()>,
    tab: TabId,
}

/// A path such as `/forms/form-post.html` is on `ORIGIN_A`; anything else is a whole URL.
fn full(url: &str) -> String {
    if url.starts_with('/') {
        a(url)
    } else {
        url.to_owned()
    }
}

/// Gives the browser back to the agent when a case left a person holding it or the agent
/// paused (a help request was withdrawn by the cancel before), and says so on stderr.
async fn give_back() {
    let state = control::state().await;
    let action = match state.control {
        ControlState::Agent => return,
        ControlState::Human => "release",
        ControlState::Paused => "resume",
        ControlState::HelpRequested => "take",
    };
    eprintln!("reset: the state was {}; {action}", state.control);
    let json = serde_json::json!({"by": "e2e reset"});
    if let Err(refusal) = control::control(action, &json).await {
        panic!("reset: {action}: {refusal:?}");
    }
    if action == "take"
        && let Err(refusal) = control::control("release", &json).await
    {
        panic!("reset: release: {refusal:?}");
    }
}

impl Session {
    /// Waits for the daemon, then leaves exactly one tab, active, showing `url`, with the
    /// browser in the agent's hands.
    pub async fn open(url: &str) -> Self {
        let turn = TURN.lock().await;
        env().wait_ready(Duration::from_secs(60)).await;
        let mut session = Self {
            _turn: turn,
            tab: TabId(0),
        };
        session.tab = session.reset(&full(url)).await;
        session
    }

    /// The tab the session opened.
    #[must_use]
    pub fn tab(&self) -> TabId {
        self.tab
    }

    /// Leaves one new tab on `url`, whatever the case before left behind: calls still running,
    /// tabs up to the limit, open dialogs, tabs still loading. It closes down first and opens
    /// last, so a full tab budget cannot stop it.
    async fn reset(&self, url: &str) -> TabId {
        self.cancel_leftovers().await;
        give_back().await;
        let old = self.close_down().await;
        let opened = self
            .act(json!({
                "steps": [{"do": "tab", "op": "new", "url": url}],
                "max_chars": MIN_MAX_CHARS
            }))
            .await
            .ok();
        let tab = opened
            .observation
            .expect("an observation after tab new")
            .page
            .tab;
        if let Some(old) = old {
            self.close(tab, old).await;
        }
        let page = self
            .snapshot(json!({"max_chars": MIN_MAX_CHARS}))
            .await
            .ok()
            .page;
        assert_eq!(
            (page.tab, page.tabs, page.url.as_str(), page.dialog),
            (tab, 1, url, None),
            "the session should start with one tab on {url}"
        );
        tab
    }

    /// Cancels the calls a failed case may have left running (a task or a `podman exec` that
    /// outlived it), so that they do not hold the browser. Says on stderr what it cancelled.
    async fn cancel_leftovers(&self) {
        let answer = env()
            .control
            .post("/v1/cancel", b"{}".to_vec())
            .await
            .unwrap_or_else(|error| panic!("POST /v1/cancel: {error}"));
        let body = String::from_utf8_lossy(&answer.body);
        assert_eq!(answer.status, 200, "POST /v1/cancel {{}}: {body}");
        let cancelled: Value = serde_json::from_slice(&answer.body)
            .unwrap_or_else(|error| panic!("POST /v1/cancel {{}}: {error}: {body}"));
        if cancelled["cancelled"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
        {
            eprintln!("reset: cancelled calls an earlier case left running: {cancelled}");
        }
    }

    /// Answers dialogs and closes the active tab until one tab is left, and returns that tab;
    /// `None` when no tab is open at all.
    async fn close_down(&self) -> Option<TabId> {
        let mut last = String::new();
        let mut unread = 0;
        for _ in 0..3 * MOST_TABS {
            let shot: Reply<SnapshotData> = self
                .call(ToolName::Snapshot, json!({"max_chars": MIN_MAX_CHARS}))
                .await;
            let Some(data) = shot.response.data else {
                if shot
                    .response
                    .error
                    .as_ref()
                    .is_some_and(|error| error.code == ErrorCode::NotFound)
                {
                    return None;
                }
                // The browser may be restarting after a case that killed it; more than that is
                // not something a reset should work around.
                shot.text().clone_into(&mut last);
                unread += 1;
                assert!(unread < 3, "reset cannot read the active tab:\n{last}");
                env().wait_ready(Duration::from_secs(60)).await;
                continue;
            };
            unread = 0;
            let page = data.page;
            let step = if page.dialog.is_some() {
                json!({"do": "dialog", "op": "dismiss"})
            } else if page.tabs > 1 {
                json!({"do": "tab", "op": "close"})
            } else {
                return Some(page.tab);
            };
            let done = self
                .act(json!({"tab": page.tab, "steps": [step], "observe": "none"}))
                .await;
            done.text().clone_into(&mut last);
        }
        panic!("reset could not get down to one tab; the last answer was:\n{last}");
    }

    /// Closes `other`, a tab this case opened, from the session's tab, and returns how many
    /// tabs are open afterwards. For a case that opens many tabs: it should leave one.
    pub async fn close_tab(&self, other: TabId) -> Option<u32> {
        self.close(self.tab, other).await
    }

    /// Closes `other` from `from`, answering a dialog that holds it first, and returns how many
    /// tabs are open afterwards when the answer says. A tab that is gone already is fine.
    async fn close(&self, from: TabId, other: TabId) -> Option<u32> {
        let close = json!({
            "tab": from,
            "steps": [{"do": "tab", "op": "close", "id": other}],
            "max_chars": MIN_MAX_CHARS
        });
        let mut reply = self.act(close.clone()).await;
        if reply
            .response
            .error
            .as_ref()
            .is_some_and(|error| error.code == ErrorCode::DialogOpen)
        {
            self.act(json!({
                "tab": other,
                "steps": [{"do": "dialog", "op": "dismiss"}],
                "observe": "none"
            }))
            .await;
            reply = self.act(close).await;
        }
        Some(reply.response.data?.observation?.page.tabs)
    }

    /// Sends one tool call with the agent token and returns the HTTP answer as it is. The
    /// client's own time limit fails a test whose call hangs.
    pub async fn send(&self, call_id: CallId, tool: ToolName, arguments: Value) -> Answer {
        env()
            .agent
            .call_tool(tool, call_id, "e2e", arguments)
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", tool.as_str()))
    }

    /// A tool call under `call_id`, read as the tool's response type.
    pub async fn call_as<D: DeserializeOwned>(
        &self,
        call_id: CallId,
        tool: ToolName,
        arguments: Value,
    ) -> Reply<D> {
        let what = format!("{} {arguments}", tool.as_str());
        Reply::read(&what, &self.send(call_id, tool, arguments).await)
    }

    /// A tool call under a new call id.
    pub async fn call<D: DeserializeOwned>(&self, tool: ToolName, arguments: Value) -> Reply<D> {
        let call_id = new_call_id("e2e").unwrap_or_else(|error| panic!("{error}"));
        self.call_as(call_id, tool, arguments).await
    }

    pub async fn act(&self, arguments: Value) -> Reply<ActData> {
        self.call(ToolName::Act, arguments).await
    }

    /// `act` with these steps and nothing else.
    pub async fn steps(&self, steps: Value) -> Reply<ActData> {
        self.act(json!({"steps": steps})).await
    }

    /// `act` with these steps, which must all succeed.
    pub async fn run(&self, steps: Value) -> ActData {
        self.steps(steps).await.ok()
    }

    /// `act` with these steps, as a person would have it: a step the guard stops for approval
    /// (default policy `ask`) is approved by `by` with the control token, and the act is sent
    /// again with the token under a new call id. Returns what the second act did and what the
    /// person was asked to approve; the steps must all succeed.
    pub async fn run_approved(&self, steps: Value, by: &str) -> (ActData, GuardedStep) {
        let stopped = self.steps(steps.clone()).await;
        stopped.failed(ErrorCode::ApprovalRequired);
        let facts = stopped
            .data()
            .steps
            .iter()
            .find_map(|step| step.approval.clone())
            .unwrap_or_else(|| panic!("approval_required without the facts:\n{}", stopped.text()));
        let id = facts
            .facts
            .approval_id
            .unwrap_or_else(|| panic!("approval_required without an id:\n{}", stopped.text()));
        let token = control::approve(id, by, None)
            .await
            .unwrap_or_else(|refusal| panic!("approving {id}: {refusal:?}"))
            .token;
        let done = self
            .act(json!({"steps": steps, "approval": token}))
            .await
            .ok();
        (done, facts)
    }

    pub async fn goto(&self, url: &str) -> ActData {
        self.run(json!([{"do": "goto", "url": full(url)}])).await
    }

    pub async fn snapshot(&self, arguments: Value) -> Reply<SnapshotData> {
        self.call(ToolName::Snapshot, arguments).await
    }

    pub async fn find(&self, arguments: Value) -> FindData {
        self.call(ToolName::Find, arguments).await.ok()
    }

    pub async fn extract(&self, arguments: Value) -> Reply<ExtractData> {
        self.call(ToolName::Extract, arguments).await
    }

    /// What `find` lists with exactly this accessible name, of this role when one is given.
    pub async fn named(&self, role: Option<&str>, name: &str) -> Vec<FindMatch> {
        let mut arguments = json!({"text": name, "limit": MAX_FIND_LIMIT});
        if let Some(role) = role {
            arguments["role"] = json!(role);
        }
        let found = self.find(arguments).await;
        found
            .matches
            .into_iter()
            .filter(|found| found.name == name)
            .collect()
    }

    /// The ref of the one element of `role` named exactly `name`, anywhere in the tab.
    pub async fn ref_of(&self, role: &str, name: &str) -> Ref {
        let matches = self.named(Some(role), name).await;
        assert_eq!(
            matches.len(),
            1,
            "expected one {role} named {name:?}, found {matches:#?}"
        );
        matches[0].target
    }

    pub async fn click(&self, role: &str, name: &str) -> ActData {
        let target = self.ref_of(role, name).await;
        self.run(json!([{"do": "click", "ref": target}])).await
    }

    pub async fn fill(&self, role: &str, name: &str, text: &str) -> ActData {
        let target = self.ref_of(role, name).await;
        self.run(json!([{"do": "fill", "ref": target, "text": text}]))
            .await
    }

    /// The whole tab as the model would read it: a full snapshot's text, every frame included.
    pub async fn page_text(&self) -> String {
        let shot = self
            .snapshot(json!({"mode": "full", "max_chars": MAX_MAX_CHARS}))
            .await;
        shot.text().to_owned()
    }

    /// What `read` finds in the whole tab (`page_text`), read again every 200 ms until it finds
    /// something, for at most 10 s: for what a page shows a moment after its cause, such as
    /// input through the live view or the window's place. Panics with the last text read,
    /// saying it waited for `what`.
    pub async fn page_when<T>(&self, what: &str, read: impl Fn(&str) -> Option<T>) -> T {
        let deadline = Instant::now() + PAGE_WAIT;
        loop {
            let text = self.page_text().await;
            if let Some(found) = read(&text) {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "no {what} within {PAGE_WAIT:?}; the page last read:\n{text}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The screen point a page shows after `prefix`, such as `입력란 위치: 640,380` (the
    /// pages of qa/fixtures/site/README.md, section 22), once it is on the 1280x800 screen. A new
    /// tab's script may run before Chromium has told the page where its window is; the pages
    /// say `계산 전` until then and look again by themselves.
    pub async fn point(&self, prefix: &str) -> (u16, u16) {
        self.page_when(
            &format!("point on the 1280x800 screen after {prefix:?}"),
            |text| screen_point(text, prefix),
        )
        .await
    }

    /// Checks that the page shows `text`, as the daemon's `wait` step reads the page: at once
    /// when it is there, else within the step limit.
    pub async fn sees(&self, text: &str) {
        let wait = self
            .act(json!({"steps": [{"do": "wait", "text": text}], "observe": "none"}))
            .await;
        if !wait.is_ok() {
            let page = self.page_text().await;
            panic!("the page does not show {text:?}: {}\n{page}", wait.text());
        }
    }

    /// Checks that the page does not show `text`, after giving text still on its way a second
    /// to appear. Text that would come later than that passes; wait for its cause first.
    pub async fn lacks(&self, text: &str) {
        self.act(json!({"steps": [{"do": "wait", "ms": LATE_TEXT}], "observe": "none"}))
            .await
            .ok();
        let page = self.page_text().await;
        assert!(!page.contains(text), "the page shows {text:?}:\n{page}");
    }
}

/// The point `X,Y` that follows `prefix` in `text` when it is on the 1280x800 screen: not
/// when the page shows none yet (`계산 전`), nor one off the screen such as `0,-455` (the
/// window's place not known yet when it was computed).
fn screen_point(text: &str, prefix: &str) -> Option<(u16, u16)> {
    let rest = &text[text.find(prefix)? + prefix.len()..];
    let digits: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '-')
        .collect();
    let (x, y) = digits.split_once(',')?;
    let (x, y): (u16, u16) = (x.parse().ok()?, y.parse().ok()?);
    ((1..1280).contains(&x) && (1..800).contains(&y)).then_some((x, y))
}

/// The `value="…"` of the outline line of the text field named `name` in `page` (a snapshot's
/// text); empty when the line has none.
#[must_use]
pub fn field_value(page: &str, name: &str) -> String {
    let named = format!("textbox \"{name}\"");
    let line = page
        .lines()
        .find(|line| line.contains(&named))
        .unwrap_or_else(|| panic!("no {named} line:\n{page}"));
    line.split_once("value=\"")
        .and_then(|(_, rest)| rest.rsplit_once('"'))
        .map_or_else(String::new, |(value, _)| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_counts_only_when_it_is_on_the_screen() {
        let shown = |line: &str| format!("- paragraph \"{line}\"\n- paragraph \"포커스: 없음\"");
        let at = "입력란 위치: ";
        assert_eq!(
            screen_point(&shown("입력란 위치: 640,345"), at),
            Some((640, 345))
        );
        for line in [
            "입력란 위치: 계산 전",
            "입력란 위치: 0,-455",
            "입력란 위치: 640,-3",
            "입력란 위치: 1280,345",
            "입력란 위치: 640,800",
            "입력란 위치: 640",
            "단추 위치: 640,345",
        ] {
            assert_eq!(screen_point(&shown(line), at), None, "{line}");
        }
    }

    #[test]
    fn a_path_is_on_origin_a() {
        assert_eq!(
            full("/forms/form-post.html"),
            "http://127.0.0.1:18080/forms/form-post.html"
        );
        assert_eq!(full("http://localhost:18081/"), "http://localhost:18081/");
    }
}
