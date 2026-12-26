//! The tool calls: `POST /v1/tools/{tool}`, the envelope around a call, and `POST /v1/cancel`.
//!
//! A request whose body is not the tool's arguments is refused with 400; everything a tool
//! itself says, errors included, is a 200 with `{ok, text, data, error}`.
//!
//! A call runs in a task of its own, so that it ends in an orderly way when the client goes
//! away: closing the connection drops the handler, which cancels the call, and the call then
//! finishes its current step, lists the rest as not run, and is done. For `act` that task also
//! writes the response to the journal, whether or not anyone still waits for it, and the call
//! is cancelled only when the last request that waits for it has gone ([`crate::calls`]).
//!
//! Once the steps of an `act` have run, its answer says what they did, whatever fails after
//! them: the numbers a call may give out are reserved before it begins ([`crate::marks`]), and
//! an `act` that began and has no answer is never said to be safe to send again.
//!
//! What an `act` leaves for the trace is handed over after its response is made and is written
//! by another task ([`crate::trace`]): the call does not wait for it.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use nb_api::control::{CancelRequest, CancelResponse, TRACE_AFTER, TRACE_BEFORE, TraceRecord};
use nb_api::tools::{
    ActArgs, ActData, Arguments, ExtractArgs, FindArgs, SnapshotArgs, ToolRequest, ToolResponse,
};
use nb_api::{ApiError, CallId, ErrorCode, ErrorResponse, ToolName};
use nb_driver::{Cancel, Counters, Driver, Traced};
use serde::Serialize;

use super::routes::AppState;
use crate::calls::{self, Begin, Ticket};
use crate::journal::fingerprint;
use crate::marks;
use crate::trace::ActTrace;

pub fn routes(grants: Option<&nb_api::site::SiteTools>) -> Router<AppState> {
    let mut router = Router::new().route("/v1/cancel", post(cancel));
    router = router.route(
        "/v1/tools/_catalog",
        axum::routing::get(|State(app): State<AppState>| async move {
            Json(app.config.plugin_catalog())
        }),
    );
    // Mount just this generation's granted routes. Unknown paths retain
    // the API's usual 404 envelope and never enter dispatch.
    let plugins = grants.into_iter().flat_map(|s| s.names().iter().copied());
    for tool in ToolName::ALL.into_iter().chain(plugins) {
        router = router.route(
            &format!("/v1/tools/{}", tool.as_str()),
            post(move |State(app), body: Bytes| dispatch(app, tool, body)),
        );
    }
    router
}

/// Agent operations, shared by REST, the local sockets and HTTP MCP.
pub(super) async fn dispatch(app: AppState, tool: ToolName, body: Bytes) -> Response {
    if !app.config.allowed(tool) {
        return super::control::refused(ApiError::new(
            ErrorCode::Forbidden,
            "tool outside this workspace's allowed set",
        ));
    }
    match tool {
        ToolName::Snapshot => {
            read(
                app,
                &body,
                |driver, args: SnapshotArgs, cancel| async move {
                    driver.snapshot(&args, &cancel).await
                },
            )
            .await
        }
        ToolName::Find => {
            read(app, &body, |driver, args: FindArgs, cancel| async move {
                driver.find(&args, &cancel).await
            })
            .await
        }
        ToolName::Extract => {
            read(app, &body, |driver, args: ExtractArgs, cancel| async move {
                driver.extract(&args, &cancel).await
            })
            .await
        }
        ToolName::Act => act(app, body).await,
        ToolName::RequestHelp => super::help::request_help(app, body).await,
        site @ ToolName::Plugin(_) => super::site::run(app, site, body).await,
    }
}

/// `act`: run once per `call_id`, and answered from the journal after that.
async fn act(app: AppState, body: Bytes) -> Response {
    let request = match accepted::<ActArgs>(&app, &body, Driver::validate) {
        Ok(request) => request,
        Err(refusal) => return refusal,
    };
    let (id, caller, mut arguments) = (request.call_id, request.caller, request.arguments);
    // The arguments as this daemon writes them, so that spacing and key order do not matter.
    // Nothing of an approval token reaches the journal, not even through the fingerprint:
    // only that the call brought one.
    let approval = arguments.approval.take();
    let args = match serde_json::to_vec(&arguments) {
        Ok(mut printed) => {
            if approval.is_some() {
                printed.extend_from_slice(b"+approval");
            }
            fingerprint(&printed)
        }
        Err(error) => return json(failed("act", &error.to_string())),
    };
    arguments.approval = approval;
    // An act nobody waits for is cancelled at once: its steps would go on unseen.
    journaled(&app, ToolName::Act, &id, args, None, |ticket| {
        run_act(app.clone(), id.clone(), caller, arguments, ticket)
    })
    .await
}

/// A call of a journaled tool (`act`, `request_help`, site actions) under `id`, whose arguments have the
/// fingerprint `args`: run by `run` if it is new, answered from the call that runs or from the
/// journal if it is known. A new call the agent may not make now (a person has the browser,
/// the agent is paused) is answered so and leaves nothing in the journal: it did nothing,
/// and its id is free for when the agent may. `grace` is for how long the call runs on when
/// every request that waited for it has gone.
pub(super) async fn journaled<Fut>(
    app: &AppState,
    tool: ToolName,
    id: &CallId,
    args: u64,
    grace: Option<Duration>,
    run: impl FnOnce(Ticket) -> Fut,
) -> Response
where
    Fut: Future<Output = ()> + Send + 'static,
{
    let begun = app.calls.begin(id, args, grace, || app.control.admit(tool));
    let plugin = tool.is_plugin();
    let tool = tool.as_str();
    match begun {
        // Whoever waits for the call holds its `outcome`; the call is cancelled when the last
        // of them has gone, not when the request that began it has.
        Begin::Run(ticket, outcome) => {
            app.calls.spawn(run(ticket));
            answer(tool, id, calls::outcome(outcome).await)
        }
        Begin::Wait(outcome) => answer(tool, id, calls::outcome(outcome).await),
        Begin::Replay(body) => json(body),
        Begin::Conflict if plugin => super::site::stop("call_conflict"),
        Begin::Conflict => said(&ApiError::new(
            ErrorCode::CallConflict,
            format!(
                "call_id {} belongs to another call: an act or a request_help with other \
                 arguments",
                id.as_str()
            ),
        )),
        Begin::Unfinished => said(&unfinished(
            tool,
            id,
            "began before the browser service restarted",
        )),
        Begin::Stopping => said(&ApiError::new(
            ErrorCode::Cancelled,
            "the browser service is stopping; nothing was done",
        )),
        Begin::Refused(refused) => said(&refused),
        Begin::Failed(error) => {
            let journal = app.config.journal_dir();
            let why = format!(
                "the call journal in {} cannot be used ({error}), so nothing was done",
                journal.display()
            );
            json(failed(tool, &why))
        }
    }
}

/// Runs an `act` to its response and records it.
async fn run_act(app: AppState, id: CallId, caller: Option<String>, args: ActArgs, ticket: Ticket) {
    let before = app.driver.counters();
    let body = match app.calls.cover(before) {
        Ok(()) => {
            let started_at_ms = crate::control::wall_ms();
            let (response, traced) = app.driver.act(&id, &args, &ticket.listed.cancel).await;
            // The steps ran. Whatever fails from here on, the answer says what they did.
            let response = match covered(&app, before) {
                Ok(()) => response,
                Err(error) => without_page(response, &unsaved(&app, &error)),
            };
            let body = serde_json::to_vec(&response).unwrap_or_else(|error| {
                tracing::error!(%error, "an act's result cannot be written as JSON");
                body_of(&unfinished(
                    "act",
                    &id,
                    "ran, and its result could not be written",
                ))
            });
            // The answer first: whoever waits for it does not wait for the trace.
            app.calls.finish(ticket, body);
            leave_trace(&app, id, caller, started_at_ms, response, traced);
            return;
        }
        Err(error) => {
            let why = format!("no step was run, because {}", unsaved(&app, &error));
            failed("act", &why)
        }
    };
    app.calls.finish(ticket, body);
}

/// Hands what an `act` did to the trace. A call that never got to its steps (refused while a
/// person has the browser, no browser, a tab that is gone) leaves nothing.
fn leave_trace(
    app: &AppState,
    id: CallId,
    caller: Option<String>,
    started_at_ms: u64,
    response: ToolResponse<ActData>,
    traced: Traced,
) {
    let (Some(trace), Some(data)) = (&app.trace, response.data) else {
        return;
    };
    let mut screenshots_skipped = BTreeMap::new();
    for (name, skipped) in [
        (TRACE_BEFORE, traced.before_skipped),
        (TRACE_AFTER, traced.after_skipped),
    ] {
        if let Some(why) = skipped {
            screenshots_skipped.insert(name.to_owned(), why);
        }
    }
    trace.act(ActTrace {
        record: TraceRecord {
            call_id: id,
            caller,
            started_at_ms,
            elapsed_ms: data.elapsed_ms,
            url_before: traced.url_before,
            url_after: traced.url_after,
            steps: data.steps,
            error: response.error,
            snapshot_id: data
                .observation
                .map(|observation| observation.view.snapshot_id),
            screenshots: Vec::new(),
            screenshots_skipped,
        },
        before: traced.before,
        after: traced.after,
    });
}

/// An `act` result without its page, for a call whose new refs cannot be kept from being
/// given out again by a restarted daemon. What the steps did stays as it is.
fn without_page(mut response: ToolResponse<ActData>, why: &str) -> ToolResponse<ActData> {
    tracing::error!(why, "an act's result goes out without its page");
    if let Some(data) = &mut response.data
        && data.observation.take().is_some()
    {
        response.text = format!(
            "{}[note] the page is not shown, because {why}; take a snapshot to see it\n",
            data.account(response.error.as_ref())
        );
    }
    response
}

/// What is said of an `act` that began and has no result. Never that it can be sent again:
/// some of its steps may have run.
pub(super) fn unfinished(tool: &str, id: &CallId, how: &str) -> ApiError {
    ApiError::new(
        ErrorCode::BrowserRestarted,
        format!(
            "the {tool} with call_id {} {how}; how far it got is not known, and it was not run \
             again",
            id.as_str()
        ),
    )
}

/// After a call that began at `before`: the numbers it gave out are under the marks made for
/// it, or the marks are moved now.
fn covered(app: &AppState, before: Counters) -> std::io::Result<()> {
    let after = app.driver.counters();
    if marks::within(before, after) {
        Ok(())
    } else {
        app.calls.cover(after)
    }
}

/// Why a call that needs new numbers kept cannot go on.
fn unsaved(app: &AppState, error: &std::io::Error) -> String {
    format!(
        "the numbers for refs cannot be saved in {} ({error})",
        app.config.journal_dir().display()
    )
}

/// `POST /v1/cancel`: stops the call with this id, or every call, between steps and in waits.
async fn cancel(State(app): State<AppState>, body: Bytes) -> Response {
    let request: CancelRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(error) => return refused(&ApiError::invalid_argument(error.to_string())),
    };
    let cancelled = app.calls.cancel(request.call_id.as_ref());
    Json(CancelResponse { cancelled }).into_response()
}

/// Cancels the call when the handler is dropped before the call is done.
struct CancelOnDrop(Cancel);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        // A read has no steps to be past: this always stops it, if it still runs.
        let _ = self.0.cancel();
    }
}

/// The request as a call of the tool `A`, or the 400 that says why it is not one. `accept` is
/// what this daemon's settings say about the arguments, after the tool's own rules for them.
pub(super) fn accepted<A: Arguments>(
    app: &AppState,
    body: &[u8],
    accept: impl FnOnce(&Driver, &A) -> Result<(), ApiError>,
) -> Result<ToolRequest<A>, Response> {
    let request: ToolRequest<A> = serde_json::from_slice(body)
        .map_err(|error| refused(&ApiError::invalid_argument(error.to_string())))?;
    request
        .check()
        .and_then(|()| accept(&app.driver, &request.arguments))
        .map_err(|error| refused(&error))?;
    Ok(request)
}

/// Runs one call of a tool that only reads. It is run every time it is asked for.
async fn read<A, F, Fut>(app: AppState, body: &[u8], run: F) -> Response
where
    A: Arguments + Send + 'static,
    A::Data: Serialize + Send + 'static,
    F: FnOnce(Driver, A, Cancel) -> Fut + Send + 'static,
    Fut: Future<Output = ToolResponse<A::Data>> + Send + 'static,
{
    let request = match accepted::<A>(&app, body, |_, _| Ok(())) {
        Ok(request) => request,
        Err(refusal) => return refusal,
    };
    let tool = A::TOOL.as_str();
    let listed = app.calls.list(&request.call_id);
    let guard = CancelOnDrop(listed.cancel.clone());
    let (answer, response) = tokio::sync::oneshot::channel();
    app.calls.clone().spawn(async move {
        let before = app.driver.counters();
        if let Err(error) = app.calls.cover(before) {
            let why = format!("nothing was read, because {}", unsaved(&app, &error));
            let _ = answer.send(failed(tool, &why));
            return;
        }
        let response = run(app.driver.clone(), request.arguments, listed.cancel.clone()).await;
        let body = match (serde_json::to_vec(&response), covered(&app, before)) {
            (Ok(body), Ok(())) => body,
            (Err(error), _) => failed(tool, &error.to_string()),
            // A read changes nothing, so asking again is safe.
            (_, Err(error)) => {
                let why = format!("the result is withheld, because {}", unsaved(&app, &error));
                failed(tool, &why)
            }
        };
        let _ = answer.send(body);
    });
    let body = match response.await {
        Ok(body) => body,
        Err(error) => match guard.0.stopped() {
            Some(stopped) => body_of(&stopped),
            None => failed(tool, &error.to_string()),
        },
    };
    drop(guard);
    json(body)
}

/// The body of a call that broke inside the daemon without having acted.
pub(super) fn failed(tool: &str, why: &str) -> Vec<u8> {
    tracing::error!(tool, why, "a tool call broke");
    let error = ApiError::new(
        ErrorCode::Internal,
        format!("{tool} failed inside the daemon: {why}"),
    );
    body_of(&error)
}

/// A tool's response that is only an error.
pub(super) fn body_of(error: &ApiError) -> Vec<u8> {
    let response = ToolResponse::<()>::new(format!("{error}\n"), None, Some(error.clone()));
    serde_json::to_vec(&response).unwrap_or_default()
}

/// 200: what the daemon itself says about a call, in a tool's words.
fn said(error: &ApiError) -> Response {
    json(body_of(error))
}

/// The response of a call that ran in its own task; `None` when the task ended without one.
fn answer(tool: &str, id: &CallId, body: Option<Bytes>) -> Response {
    if let Some(body) = body {
        return json(body);
    }
    tracing::error!(tool, call_id = id.as_str(), "a call ended without a result");
    said(&unfinished(
        tool,
        id,
        "broke off inside the browser service",
    ))
}

pub(super) fn json(body: impl IntoResponse) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// 400: the request is not a call of this tool.
fn refused(error: &ApiError) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ErrorResponse::from(error.clone())),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use serde_json::{Value, json};
    use tokio::sync::watch;
    use tokio::task::JoinHandle;
    use tower::ServiceExt;

    use super::*;
    use crate::browser::BrowserState;
    use crate::config::Config;
    use crate::journal::tests::Scratch;

    /// The tool routes of a daemon on a volume of its own, to which no browser ever comes.
    struct Tools {
        router: Router,
        calls: calls::Calls,
        journal: PathBuf,
        _browser: watch::Sender<BrowserState>,
        volume: Scratch,
    }

    impl Tools {
        fn new() -> Self {
            let volume = Scratch::new();
            let data = volume.0.to_string_lossy().into_owned();
            let config = Config::from_lookup(|name| {
                (name == "BUDEUL_BROWSER_DATA_DIR").then(|| data.clone())
            })
            .unwrap();
            let journal = config.journal_dir();
            fs::create_dir_all(&journal).unwrap();
            let (browser, state) = watch::channel(BrowserState::default());
            let app = AppState::open(Arc::new(config), state, Instant::now()).unwrap();
            Self {
                calls: app.calls.clone(),
                router: routes(None).with_state(app),
                journal,
                _browser: browser,
                volume,
            }
        }

        /// A tool call in a task, as a client that waits for the answer.
        fn call(&self, tool: &str, call_id: &str, arguments: &Value) -> JoinHandle<Vec<u8>> {
            let router = self.router.clone();
            let body = json!({"call_id": call_id, "arguments": arguments}).to_string();
            let request = Request::post(format!("/v1/tools/{tool}"))
                .body(Body::from(body))
                .unwrap();
            tokio::spawn(async move {
                let response = router.oneshot(request).await.unwrap();
                to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap()
                    .to_vec()
            })
        }

        async fn answer(&self, tool: &str, call_id: &str, arguments: &Value) -> Value {
            let body = self.call(tool, call_id, arguments).await.unwrap();
            serde_json::from_slice(&body).unwrap()
        }
    }

    /// Every file under `dir`, read whole.
    fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(files(&path));
            } else {
                let bytes = fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
        found
    }

    fn holds(bytes: &[u8], text: &str) -> bool {
        bytes
            .windows(text.len())
            .any(|window| window == text.as_bytes())
    }

    /// Lets the tasks that can run do so, without letting time pass.
    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    /// The journal tells a call that comes again from another by a fingerprint of the
    /// arguments. The arguments themselves, with the text an agent wanted typed, are nowhere
    /// on the volume, whether the call ran or was refused.
    #[tokio::test(start_paused = true)]
    async fn the_text_an_act_was_sent_is_not_on_the_volume() {
        let tools = Tools::new();
        let secret = "hunter2-Zq9-correct-horse";
        let arguments = json!({"steps": [
            {"do": "fill", "ref": "e5", "text": secret},
            {"do": "type", "text": secret},
        ]});
        let response = tools.answer("act", "c1", &arguments).await;
        assert_eq!(response["error"]["code"], "browser_restarted");
        assert!(!response.to_string().contains(secret), "{response}");
        // And asked for again, which is answered from the journal.
        let again = tools.answer("act", "c1", &arguments).await;
        assert_eq!(again, response);

        let files = files(&tools.volume.0);
        let journal: Vec<_> = files
            .iter()
            .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "jsonl"))
            .collect();
        assert_eq!(journal.len(), 1, "{files:?}");
        let records = String::from_utf8(journal[0].1.clone()).unwrap();
        assert!(
            records.contains(r#""t":"start","id":"c1""#)
                && records.contains(r#""t":"result","id":"c1""#),
            "{records}"
        );
        for (path, bytes) in &files {
            assert!(!holds(bytes, secret), "{}", path.display());
            assert!(!holds(bytes, "\"steps\""), "{}", path.display());
        }
    }

    /// The numbers a call may give out are saved before it begins. When they cannot be, the
    /// call is refused before its first step, at once, and says so.
    #[tokio::test(start_paused = true)]
    async fn a_call_whose_numbers_cannot_be_saved_does_nothing() {
        let tools = Tools::new();
        // Nothing can be written where the counters file is made.
        fs::create_dir(tools.journal.join("counters.json.new")).unwrap();
        let began = tokio::time::Instant::now();
        let steps = json!({"steps": [{"do": "wait", "ms": 50}]});
        let act = tools.answer("act", "c1", &steps).await;
        assert_eq!(began.elapsed(), Duration::ZERO);
        assert_eq!(act["error"]["code"], "internal");
        let text = act["text"].as_str().unwrap();
        assert!(
            text.starts_with(
                "internal: act failed inside the daemon: no step was run, because the numbers \
                 for refs cannot be saved in "
            ),
            "{text}"
        );
        let read = tools.answer("snapshot", "s1", &json!({})).await;
        assert_eq!(began.elapsed(), Duration::ZERO);
        let text = read["text"].as_str().unwrap();
        assert!(
            text.starts_with("internal: snapshot failed inside the daemon: nothing was read,"),
            "{text}"
        );

        // Once they can be saved, calls run again: this one waits for the browser.
        fs::remove_dir(tools.journal.join("counters.json.new")).unwrap();
        let waiting = tools.call("act", "c2", &steps);
        settle().await;
        assert!(!waiting.is_finished());
        assert!(tools.journal.join("counters.json").exists());
        waiting.abort();
    }

    fn acted() -> ToolResponse<ActData> {
        let data: ActData = serde_json::from_value(json!({
            "steps": [
                {"step": {"do": "click", "ref": "e12"}, "status": "ok"},
                {"step": {"do": "back"}, "status": "not_run"},
            ],
            "elapsed_ms": 420,
            "observation": {
                "page": {"tab": "t1", "tabs": 1, "url": "https://shop.example/paid", "title": "결제 완료"},
                "view": {"top": 0, "bottom": 800, "page_height": 800, "snapshot_id": "s7", "control": "agent"},
            },
        }))
        .unwrap();
        let error = ApiError::new(ErrorCode::Cancelled, "stopped on request");
        let page = data
            .observation
            .as_ref()
            .map(|page| page.head().to_string());
        let text = format!(
            "{}{}- button \"확인\" [e4100]\n",
            data.account(Some(&error)),
            page.unwrap_or_default()
        );
        ToolResponse::new(text, Some(data), Some(error))
    }

    /// The steps of an `act` ran, and then the numbers of the refs in its page cannot be saved.
    /// The answer keeps what the steps did and how the call ended, and loses only the page:
    /// it is not an error that invites sending the steps again.
    #[test]
    fn an_act_that_ran_keeps_its_result_when_its_refs_cannot_be_saved() {
        let whole = acted();
        assert!(whole.text.contains("[browser] tab t1 of 1") && whole.text.contains("e4100"));
        let kept = without_page(
            whole.clone(),
            "the numbers for refs cannot be saved in /data/journal (No space left on device)",
        );
        assert_eq!((kept.ok, &kept.error), (whole.ok, &whole.error));
        let data = kept.data.unwrap();
        assert_eq!(data.steps, whole.data.as_ref().unwrap().steps);
        assert_eq!(data.observation, None);
        assert_eq!(
            kept.text,
            "[act] 1 of 2 steps ok · step 2 not run · 420 ms\n\
             1 click e12 ok\n\
             [stopped] cancelled: stopped on request. The call was cancelled; do not run its \
             steps again unless you are asked to.\n\
             [note] the page is not shown, because the numbers for refs cannot be saved in \
             /data/journal (No space left on device); take a snapshot to see it\n"
        );

        // A result without a page has nothing to lose.
        let mut bare = whole;
        bare.data.as_mut().unwrap().observation = None;
        bare.text = "[act] 1 of 2 steps ok\n".to_owned();
        assert_eq!(without_page(bare.clone(), "why"), bare);
    }

    /// An `act` whose task ended without an answer may have run any of its steps. What is said
    /// of it sends the model to the page, never to the same steps again.
    #[tokio::test]
    async fn an_act_that_ended_without_a_result_is_not_said_to_be_safe_to_repeat() {
        let id = CallId::try_from("c9".to_owned()).unwrap();
        let body = to_bytes(answer("act", &id, None).into_body(), usize::MAX)
            .await
            .unwrap();
        let response: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(response["ok"], false);
        assert_eq!(
            response["text"],
            "browser_restarted: the act with call_id c9 broke off inside the browser service; \
             how far it got is not known, and it was not run again. The browser restarted and \
             refs are gone; take a new snapshot and check the page before repeating any step.\n"
        );
        assert!(!response["text"].as_str().unwrap().contains("retry"));
    }

    /// A client that sent an `act` again while it ran waits for the same call. When the first
    /// client's connection breaks, the call goes on for the one that still waits; when that
    /// one goes too, the call is cancelled.
    #[tokio::test(start_paused = true)]
    async fn an_act_is_cancelled_when_the_last_request_for_it_goes_not_the_first() {
        let tools = Tools::new();
        let steps = json!({"steps": [{"do": "wait", "ms": 50}]});
        let first = tools.call("act", "c1", &steps);
        settle().await;
        let second = tools.call("act", "c1", &steps);
        settle().await;
        first.abort();
        settle().await;
        // Still running: it waits for the browser, and gives up on it as a call nobody stopped.
        assert!(!second.is_finished());
        let response: Value = serde_json::from_slice(&second.await.unwrap()).unwrap();
        assert_eq!(response["error"]["code"], "browser_restarted");

        let only = tools.call("act", "c2", &steps);
        settle().await;
        only.abort();
        settle().await;
        let began = tokio::time::Instant::now();
        let response = tools.answer("act", "c2", &steps).await;
        assert_eq!(response["error"]["code"], "cancelled");
        assert_eq!(began.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_disconnected_help_request_drains_and_late_reads_are_cancelled() {
        let tools = Tools::new();
        let args = json!({"reason":"sign_in","message":"Sign in"});
        let help = tools.call("request_help", "help", &args);
        settle().await;
        assert!(!help.is_finished());
        help.abort();
        settle().await;

        let began = tokio::time::Instant::now();
        assert_eq!(tools.calls.close(), 1);
        tools.calls.drain(began + crate::DRAIN_GRACE).await;
        let replay = tools.answer("request_help", "help", &args).await;
        assert_eq!(replay["error"]["code"], "cancelled");
        let late = tools.answer("snapshot", "late", &json!({})).await;
        assert_eq!(late["error"]["code"], "cancelled");
        assert_eq!(began.elapsed(), Duration::ZERO);
    }
}
