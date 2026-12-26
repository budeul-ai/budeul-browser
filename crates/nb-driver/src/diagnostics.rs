//! Tab-local debugging. The ordinary CDP subscription already receives these
//! events. The recorder is absent until this workspace starts it on a web tab.
//! No tool receives a CDP session, an arbitrary command, or a script to execute.
mod console;
mod cookies;
mod latency;
mod network;
mod performance;
mod redact;
mod reloads;

pub(crate) use reloads::{ReloadSeries, ReloadTarget};

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nb_api::tools::{DiagnosticOp, ExtractArgs, ExtractData, ExtractWhat, Step};
use nb_api::{ApiError, ErrorCode, TabId};
use nb_cdp::{Cdp, Event, SessionId};
use tokio::time::Instant;
use url::Url;

use crate::act::{Run, Stepped};
use crate::model::Tab;
use crate::snapshot::tab_gone;
use crate::{Cancel, Inner, extract, max_chars};

const LIFETIME: Duration = Duration::from_secs(3600);
const QUERY_LIMIT: Duration = Duration::from_secs(5);

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0
}

fn error(code: ErrorCode, text: &str) -> ApiError {
    ApiError::new(code, text.to_owned())
}

fn moved() -> ApiError {
    error(
        ErrorCode::PageChanged,
        "the tab changed during diagnostics; inspect the current page",
    )
}

fn unavailable() -> ApiError {
    error(
        ErrorCode::Internal,
        "the browser could not return this diagnostic",
    )
}

fn web(tab: &Tab) -> Result<Url, ApiError> {
    if tab.waiting_for().is_some()
        || tab.blocked_note().is_some()
        || tab.main_frame().is_none_or(|frame| frame.refused)
    {
        return Err(moved());
    }
    let mut url = Url::parse(tab.url())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .ok_or_else(|| {
            error(
                ErrorCode::InvalidArgument,
                "diagnostics need an open http or https page",
            )
        })?;
    url.set_fragment(None);
    url.set_query(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Ok(url)
}

/// A snapshot of the actual tab. Revalidate after asynchronous work, even
/// when two successive pages have exactly the same origin or URL.
struct Page {
    tab: TabId,
    doc: u64,
    activity: Instant,
    session: SessionId,
    frame: Arc<str>,
    url: Url,
    cdp: Cdp,
    simulated_latency_ms: Option<u16>,
}

impl Page {
    fn read(inner: &Inner, id: TabId) -> Result<Self, ApiError> {
        let state = inner.lock();
        let tab = state.tabs.get(&id).ok_or_else(|| tab_gone(id))?;
        let url = web(tab)?;
        Ok(Self {
            tab: id,
            doc: tab.main_frame().ok_or_else(moved)?.doc,
            activity: tab.activity.max(tab.read_activity),
            session: tab.session.clone(),
            frame: tab.main.clone(),
            url,
            cdp: state.cdp.clone().ok_or_else(unavailable)?,
            simulated_latency_ms: tab.simulated_latency_ms,
        })
    }

    fn check(&self, inner: &Inner, cancel: &Cancel) -> Result<(), ApiError> {
        self.with_tab(inner, cancel, |_| ())
    }

    fn with_tab(
        &self,
        inner: &Inner,
        cancel: &Cancel,
        use_tab: impl FnOnce(&mut Tab),
    ) -> Result<(), ApiError> {
        let mut state = inner.lock();
        if let Some(err) = cancel.stopped() {
            return Err(err);
        }
        let tab = state
            .tabs
            .get_mut(&self.tab)
            .ok_or_else(|| tab_gone(self.tab))?;
        if tab.main_frame().is_none_or(|frame| frame.doc != self.doc)
            || self.session != tab.session
            || web(tab)? != self.url
        {
            return Err(moved());
        }
        use_tab(tab);
        Ok(())
    }
}

#[derive(Default)]
struct Buffer {
    requests: network::Requests,
    console: console::Console,
}

/// At most one timer per active tab. Stopping or losing the tab drops the
/// timer immediately; inactivity does not keep diagnostic data forever.
pub(crate) struct Recording {
    origin: String,
    since: f64,
    started_ms: f64,
    verbose: bool,
    at: Instant,
    data: Arc<Mutex<Option<Buffer>>>,
    expiry: tokio::task::JoinHandle<()>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.expiry.abort();
    }
}

impl std::fmt::Debug for Recording {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recording").finish_non_exhaustive()
    }
}

impl Recording {
    fn new(origin: String, verbose: bool) -> Self {
        let data = Arc::new(Mutex::new(Some(Buffer::default())));
        let timer = Arc::clone(&data);
        let at = Instant::now();
        let since = now_ms();
        let expiry = tokio::spawn(async move {
            tokio::time::sleep_until(at + LIFETIME).await;
            timer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        });
        Self {
            origin,
            since,
            started_ms: since,
            verbose,
            at,
            data,
            expiry,
        }
    }

    fn expired(&self) -> bool {
        self.at.elapsed() >= LIFETIME
            || now_ms() - self.started_ms >= LIFETIME.as_secs_f64() * 1000.0
    }

    /// False disposes the recorder. Only the top document's own execution
    /// context can supply console entries. Other renderers cannot impersonate it.
    pub(crate) fn event(&self, tab: &Tab, event: &Event) -> bool {
        if self.expired() {
            return false;
        }
        if matches!(
            event.method(),
            "Page.frameNavigated" | "Page.navigatedWithinDocument"
        ) && (crate::origin(tab.url()) != self.origin || tab.blocked_note().is_some())
        {
            return false;
        }
        let Some(session) = event.session() else {
            return true;
        };
        let mut data = self
            .data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(data) = data.as_mut() else {
            return false;
        };
        if event.method().starts_with("Network.") {
            data.requests
                .event(event, session, &self.origin, self.since);
        } else if session == tab.session.as_str()
            && let Some(world) = tab.page_context
        {
            data.console
                .event(event, world, &self.origin, self.since, self.verbose);
        }
        true
    }

    fn text(&self, tab: &Tab, what: ExtractWhat) -> Option<String> {
        if self.expired() || crate::origin(tab.url()) != self.origin {
            return None;
        }
        let data = self
            .data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let data = data.as_ref()?;
        let mut text = format!(
            "- recording on · {} · {} s elapsed\n",
            self.origin,
            self.at.elapsed().as_secs()
        );
        if what == ExtractWhat::Requests {
            let pending = tab
                .frames
                .values()
                .filter(|frame| frame.pending || !frame.loaded)
                .count();
            let _ = writeln!(
                text,
                "- {} · {pending}/{} frames loading",
                if tab.loaded() && tab.waiting_for().is_none() {
                    "loaded"
                } else {
                    "loading"
                },
                tab.frames.len()
            );
            latency::write_note(&mut text, tab.simulated_latency_ms);
            data.requests.write(&mut text);
        } else {
            data.console.write(&mut text);
        }
        Some(text)
    }
}

impl Run<'_> {
    pub(crate) fn recording(
        &self,
        id: TabId,
        number: usize,
        step: &Step,
        op: DiagnosticOp,
    ) -> Stepped {
        self.guard(Some(id), number, step, None)?;
        let mut state = self.inner.lock();
        if let Some(error) = self.cancel.stopped() {
            return Err(error.into());
        }
        let tab = state.tabs.get_mut(&id).ok_or_else(|| tab_gone(id))?;
        match op {
            DiagnosticOp::Start | DiagnosticOp::StartVerbose => {
                let url = web(tab)?;
                tab.recording = Some(Recording::new(
                    url.origin().ascii_serialization(),
                    op == DiagnosticOp::StartVerbose,
                ));
            }
            DiagnosticOp::Stop => tab.recording = None,
            DiagnosticOp::Clear => {
                let active = tab
                    .recording
                    .as_mut()
                    .filter(|r| !r.expired())
                    .ok_or_else(not_recording)?;
                active.since = now_ms();
                *active
                    .data
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Buffer::default());
            }
            DiagnosticOp::ReloadNoCache | DiagnosticOp::ReloadSlow => {
                unreachable!("normal guarded reload path")
            }
        }
        tab.reloads = None;
        Ok(Vec::new())
    }
}

fn not_recording() -> ApiError {
    error(
        ErrorCode::WrongState,
        r#"recording is off; run act with {"steps":[{"do":"diagnostics","op":"start"}]} before reproducing the issue"#,
    )
}

impl Inner {
    pub(crate) async fn diagnostic_read(
        &self,
        args: &ExtractArgs,
        cancel: &Cancel,
    ) -> Result<(ExtractData, String), ApiError> {
        if self.options.native {
            self.lock().begin_diagnostic_read(args.what);
        }
        let id = self.ready_tab(args.tab, cancel).await?;
        let whole = if matches!(args.what, ExtractWhat::Console | ExtractWhat::Requests) {
            let state = self.lock();
            let tab = state.tabs.get(&id).ok_or_else(|| tab_gone(id))?;
            tab.recording
                .as_ref()
                .and_then(|r| r.text(tab, args.what))
                .ok_or_else(not_recording)?
        } else {
            let page = Page::read(self, id)?;
            let read = async {
                match args.what {
                    ExtractWhat::Cookies => cookies::list(&page, args).await,
                    ExtractWhat::Performance => performance::read(&page, self, cancel).await,
                    _ => unreachable!("only diagnostics"),
                }
            };
            let value = tokio::select! {
                biased;
                ()=cancel.cancelled()=>return Err(cancel.error()),
                result=tokio::time::timeout(QUERY_LIMIT,read)=>result.map_err(|_|error(ErrorCode::Timeout,"diagnostic timed out"))??,
            };
            page.check(self, cancel)?;
            value
        };
        let (range, data) = extract::page(
            &whole,
            args.offset.unwrap_or_default(),
            max_chars(args.max_chars),
        );
        let mut text = data.head(args.what, &format!("tab {id}")).to_string();
        if range.start > 0 && !whole[..range.start].ends_with('\n') {
            text.push('…');
        }
        text.push_str(&whole[range]);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let _ = write!(text, "{}", data.tail());
        Ok((data, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn expiry_releases_idle_recordings_without_another_event() {
        let recording = Recording::new("https://app.example".to_owned(), false);
        assert!(!recording.expired());
        tokio::time::advance(LIFETIME + Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert!(recording.expired());
        assert!(recording.data.lock().unwrap().is_none());
    }
}
