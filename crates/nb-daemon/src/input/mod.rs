//! What a person does in the browser from the conversation (design §8.9): which requests live,
//! for every workspace of the profile, and what became of those that ended.
//!
//! A request outlives the call that began it. The call is answered `pending` and the request
//! goes on in a task of its own ([`clerk`]), which waits for the person, shows them the fields
//! of a registered sign-in or the tab itself, and gives the browser back once the tab is clear.
//! The app that shows the requests reads them and gets tickets here; the agent asks how its own
//! stands.
//!
//! Everything is in this process's memory. The ids carry a name of this start of the daemon, so
//! that one from before is known as such.

mod clerk;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use nb_api::control::{DaemonEvent, InputRequest, InputTicketResponse};
use nb_api::tools::{HelpData, HelpReason, InputStage};
use nb_api::workspace::{Catalog, WorkspaceId};
use nb_api::{ApiError, ErrorCode, ToolName};
use nb_driver::signin::{Limits, Rules, Screen, Signin};
use nb_driver::{Cancel, Driver};
use nb_guard::GuardConfig;
use nb_input::{Door, Input};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

use crate::config::Config;
use crate::control::wall_ms;
use crate::events::Events;
use crate::http::AppState;

/// How long one question about a request waits for something to change: well inside the 30 s an
/// MCP client waits by default.
const STATUS_WAIT: Duration = Duration::from_secs(20);
/// How many ended requests of the profile are remembered, for agents that ask late.
const REMEMBERED: usize = 256;

/// The requests of one profile. Clones share them.
#[derive(Clone)]
pub struct Inputs {
    shared: Arc<Shared>,
}

struct Shared {
    area: Input,
    rules: PathBuf,
    loopback: bool,
    guard: GuardConfig,
    /// Where the profile's workspaces are registered, for the conversation of each.
    data: PathBuf,
    /// This start of the daemon, in every id.
    boot: String,
    numbers: AtomicU64,
    held: Mutex<Held>,
    /// Where the app listens: the events of the workspace that lives with the server.
    tell: Mutex<Option<Events>>,
}

#[derive(Default)]
struct Held {
    /// One at most of every workspace.
    live: BTreeMap<WorkspaceId, Arc<Request>>,
    ended: VecDeque<Arc<Request>>,
    /// Locked while a request of the workspace begins, so that two calls at once make one.
    beginning: BTreeMap<WorkspaceId, Arc<tokio::sync::Mutex<()>>>,
}

struct Request {
    id: String,
    workspace: WorkspaceId,
    reason: HelpReason,
    message: String,
    site: String,
    name: String,
    /// It began without fields to fill in.
    view: bool,
    stands: watch::Sender<Stands>,
    /// The person the app named first.
    user: Mutex<Option<String>>,
    knocks: mpsc::Sender<nb_input::Knock>,
    /// The app ended it.
    cancel: Cancel,
    task: Mutex<Option<AbortHandle>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Stands {
    Live {
        stage: InputStage,
        expires_at_ms: u64,
    },
    Ended(Result<HelpData, ApiError>),
}

impl Request {
    /// What the agent is told of it now.
    fn answer(&self) -> Result<HelpData, ApiError> {
        match &*self.stands.borrow() {
            Stands::Live { stage, .. } => Ok(HelpData::Pending {
                request_id: self.id.clone(),
                stage: *stage,
                site: self.site.clone(),
            }),
            Stands::Ended(how) => how.clone(),
        }
    }
}

/// The operator's sign-in rules as they are now.
pub fn read_rules(path: &Path, loopback: bool, guard: &GuardConfig) -> Result<Rules, String> {
    let shown = path.display();
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("cannot read {shown}: {error}"))?;
    let strict = |host: &str| guard.is_strict_host(host);
    let limits = Limits {
        loopback,
        strict: &strict,
    };
    Rules::parse(&text, &limits).map_err(|error| format!("{shown}: {error}"))
}

impl Inputs {
    pub fn new(config: &Config, settings: &nb_input::Settings) -> io::Result<Self> {
        let mut boot = [0_u8; 4];
        getrandom::fill(&mut boot).map_err(io::Error::other)?;
        Ok(Self {
            shared: Arc::new(Shared {
                area: Input::new(settings.url.clone(), settings.parents.clone()),
                rules: settings.rules.clone(),
                loopback: config.allow_loopback,
                guard: config.guard.clone(),
                data: config.profile_roots().0.to_owned(),
                boot: format!("{:08x}", u32::from_be_bytes(boot)),
                numbers: AtomicU64::new(0),
                held: Mutex::default(),
                tell: Mutex::default(),
            }),
        })
    }

    /// The tickets, sessions and page, for the input listener.
    pub fn area(&self) -> &Input {
        &self.shared.area
    }

    /// Changes are told on `events` from now on.
    pub fn tell(&self, events: Events) {
        *lock(&self.shared.tell) = Some(events);
    }

    /// The agent of `app`'s workspace asks for a person. A request that lives is the answer;
    /// there is one per workspace.
    pub async fn ask(
        &self,
        app: &AppState,
        reason: HelpReason,
        message: &str,
        cancel: &Cancel,
    ) -> Result<HelpData, ApiError> {
        let workspace = app.config.initial_workspace();
        let beginning = {
            let mut held = lock(&self.shared.held);
            Arc::clone(held.beginning.entry(workspace.clone()).or_default())
        };
        let _one = beginning.lock().await;
        if let Some(live) = self.live(workspace) {
            return live.answer();
        }
        app.control.admit(ToolName::RequestHelp)?;
        let signin = match reason {
            HelpReason::SignIn | HelpReason::TwoFactor => self.registered(app, cancel).await,
            _ => None,
        };
        if let Some(stopped) = cancel.stopped() {
            return Err(stopped);
        }
        let (about, signin, screen) = match signin {
            Some((rules, signin, screen)) => {
                let about = (signin.origin().to_owned(), signin.name().to_owned());
                (about, Some((rules, signin)), Some(screen))
            }
            None => (active_site(&app.driver)?, None, None),
        };
        let hands = clerk::Browser {
            driver: app.driver.clone(),
            signin,
            view: None,
        };
        self.begin(app, reason, message, about, hands, screen)
    }

    /// The registered sign-in that the active tab shows. Without one the person gets the tab
    /// itself, whatever the reason.
    async fn registered(&self, app: &AppState, cancel: &Cancel) -> Option<(Rules, Signin, Screen)> {
        let shared = &*self.shared;
        match read_rules(&shared.rules, shared.loopback, &shared.guard) {
            Ok(rules) => match app.driver.signin(&rules, cancel).await {
                Ok((signin, screen)) => Some((rules, signin, screen)),
                Err(why) => {
                    tracing::info!(?why, "no registered sign-in is open");
                    None
                }
            },
            Err(problem) => {
                tracing::error!(problem, "the sign-in rules cannot be used");
                None
            }
        }
    }

    /// Makes the request and its clerk. The state is `HELP_REQUESTED` from here on.
    fn begin(
        &self,
        app: &AppState,
        reason: HelpReason,
        message: &str,
        (site, name): (String, String),
        hands: impl clerk::Hands,
        screen: Option<Screen>,
    ) -> Result<HelpData, ApiError> {
        let shared = &*self.shared;
        let asked = app.control.ask_for_help(reason, message)?;
        let number = shared.numbers.fetch_add(1, Ordering::Relaxed) + 1;
        let (knocks, door) = mpsc::channel(8);
        let limit = app.config.help_timeout;
        let request = Arc::new(Request {
            id: format!("help-{}-{number}", shared.boot),
            workspace: app.config.initial_workspace().clone(),
            reason,
            message: message.to_owned(),
            site,
            name,
            view: screen.is_none(),
            stands: watch::Sender::new(Stands::Live {
                stage: InputStage::Waiting,
                expires_at_ms: wall_ms().saturating_add(millis(limit)),
            }),
            user: Mutex::default(),
            knocks,
            cancel: Cancel::new(),
            task: Mutex::default(),
        });
        tracing::info!(
            request = request.id, workspace = %request.workspace, site = request.site,
            view = request.view, "a person is asked for"
        );
        let pending = request.answer();
        let workspace = request.workspace.clone();
        let live = Arc::clone(&request);
        lock(&shared.held).live.insert(workspace, live);
        let clerk = clerk::Clerk::new(self.clone(), Arc::clone(&request), app, hands, door);
        let task = tokio::spawn(clerk.run(asked, limit, screen));
        *lock(&request.task) = Some(task.abort_handle());
        self.changed(&request);
        pending
    }

    /// How a request of `workspace` stands: at once when it has ended, or else when it changes
    /// or has not for a while.
    pub async fn status(
        &self,
        workspace: &WorkspaceId,
        id: &str,
        cancel: &Cancel,
    ) -> Result<HelpData, ApiError> {
        if id.split('-').nth(1) != Some(self.shared.boot.as_str()) {
            return Err(ApiError::new(
                ErrorCode::BrowserRestarted,
                "the browser service restarted after this request; look at the page and start a \
                 new request if the person is still needed",
            ));
        }
        let request = {
            let held = lock(&self.shared.held);
            let mut all = held.live.values().chain(&held.ended);
            all.find(|request| request.id == id && request.workspace == *workspace)
                .cloned()
        };
        let request = request.ok_or_else(|| {
            ApiError::new(
                ErrorCode::NotFound,
                format!("this workspace has no request {id}, or forgot it since"),
            )
        })?;
        let mut stands = request.stands.subscribe();
        let first = stands.borrow_and_update().clone();
        let changed = stands.wait_for(|now| matches!(now, Stands::Ended(_)) || *now != first);
        tokio::select! {
            _ = tokio::time::timeout(STATUS_WAIT, changed) => {}
            () = cancel.cancelled() => {
                let lost = || ApiError::new(ErrorCode::Cancelled, "the call was cancelled");
                return Err(cancel.stopped().unwrap_or_else(lost));
            }
        }
        request.answer()
    }

    /// Every request that lives, for the app.
    pub fn list(&self) -> Vec<InputRequest> {
        let live: Vec<_> = lock(&self.shared.held).live.values().cloned().collect();
        if live.is_empty() {
            return Vec::new();
        }
        let catalog = Catalog::read(&self.shared.data).unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot read the workspaces' conversations");
            Catalog::default()
        });
        let listed = live.into_iter().filter_map(|request| {
            let Stands::Live {
                stage,
                expires_at_ms,
            } = *request.stands.borrow()
            else {
                return None;
            };
            let spec = catalog.get(&request.workspace);
            Some(InputRequest {
                request_id: request.id.clone(),
                workspace: request.workspace.clone(),
                thread_id: spec.and_then(|spec| spec.thread_id.clone()),
                reason: request.reason,
                message: request.message.clone(),
                site: request.site.clone(),
                name: request.name.clone(),
                view: request.view,
                stage,
                expires_at_ms,
            })
        });
        listed.collect()
    }

    /// A ticket for `user` to open the request from a page of `parent`. The first user a
    /// request sees is its person.
    pub fn ticket(
        &self,
        id: &str,
        user: &str,
        parent: &str,
    ) -> Result<InputTicketResponse, ApiError> {
        let live = self.by_id(id)?;
        if !self.shared.area.takes_parent(parent) {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                "parent_origin is none of the apps that BUDEUL_BROWSER_INPUT_PARENTS lists",
            ));
        }
        let mut person = lock(&live.user);
        if person.get_or_insert_with(|| user.to_owned()) != user {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                "another person has this request",
            ));
        }
        drop(person);
        let door = Door {
            request: live.id.clone(),
            site: live.site.clone(),
            name: live.name.clone(),
            knocks: live.knocks.clone(),
        };
        let issued = self.shared.area.issue(door, user, parent);
        issued.map_err(|error| ApiError::new(ErrorCode::Internal, error.to_string()))
    }

    /// The app ends a request. What was typed is cleared first, so it may still be listed for
    /// a moment.
    pub fn cancel(&self, id: &str) -> Result<(), ApiError> {
        // Twice is once.
        let _ = self.by_id(id)?.cancel.cancel();
        Ok(())
    }

    /// The workspace closes, and its tabs with it: its request ends here.
    pub fn leave(&self, workspace: &WorkspaceId) {
        if let Some(live) = self.live(workspace) {
            if let Some(task) = lock(&live.task).take() {
                task.abort();
            }
            self.finish(&live, Err(closed()));
        }
        lock(&self.shared.held).beginning.remove(workspace);
    }

    fn live(&self, workspace: &WorkspaceId) -> Option<Arc<Request>> {
        lock(&self.shared.held).live.get(workspace).cloned()
    }

    fn by_id(&self, id: &str) -> Result<Arc<Request>, ApiError> {
        let held = lock(&self.shared.held);
        let found = held.live.values().find(|live| live.id == id);
        found.cloned().ok_or_else(|| {
            ApiError::new(
                ErrorCode::NotFound,
                "no request of this id is open; it has ended or never was",
            )
        })
    }

    /// `request` is over, unless it was already.
    fn finish(&self, request: &Arc<Request>, how: Result<HelpData, ApiError>) {
        {
            let mut held = lock(&self.shared.held);
            let live = held.live.get(&request.workspace);
            if live.is_none_or(|live| live.id != request.id) {
                return;
            }
            held.live.remove(&request.workspace);
            request.stands.send_replace(Stands::Ended(how));
            held.ended.push_back(Arc::clone(request));
            if held.ended.len() > REMEMBERED {
                held.ended.pop_front();
            }
        }
        self.changed(request);
    }

    fn changed(&self, request: &Request) {
        if let Some(events) = &*lock(&self.shared.tell) {
            events.publish(DaemonEvent::InputChanged {
                request_id: request.id.clone(),
                workspace: request.workspace.clone(),
                at_ms: wall_ms(),
            });
        }
    }
}

/// The origin of the active tab, and its host for a name.
fn active_site(driver: &Driver) -> Result<(String, String), ApiError> {
    let tabs = driver.tabs();
    let tab = tabs.iter().find(|tab| tab.active).ok_or_else(|| {
        ApiError::new(
            ErrorCode::NotFound,
            "no tab is open; open the page that the person is needed on first",
        )
    })?;
    let site = nb_driver::origin(&tab.url);
    let name = site
        .split_once("://")
        .map_or("", |(_, host)| host)
        .to_owned();
    Ok((site, name))
}

/// What became of a request whose workspace closed.
fn closed() -> ApiError {
    ApiError::new(
        ErrorCode::BrowserRestarted,
        "the browser closed this workspace during the request; its tabs are gone",
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
