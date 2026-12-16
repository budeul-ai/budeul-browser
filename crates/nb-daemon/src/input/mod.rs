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
use nb_driver::signin::{Limits, MAX_RULES_BYTES, Rules, Screen, Signin};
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
/// How many ended requests a workspace remembers.
const REMEMBERED: usize = 32;

/// The sign-in requests of one profile. Clones share them.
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
    desks: Mutex<BTreeMap<WorkspaceId, Desk>>,
    /// Where the app listens: the events of the workspace that lives with the server.
    tell: Mutex<Option<Events>>,
}

#[derive(Default)]
struct Desk {
    live: Option<Arc<Live>>,
    ended: VecDeque<(String, Result<HelpData, ApiError>)>,
    /// Held while a request begins, so that two calls at once make one.
    beginning: Arc<tokio::sync::Mutex<()>>,
}

/// One request that has not ended.
struct Live {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stands {
    stage: InputStage,
    expires_at_ms: u64,
    /// It has ended, and the desk says how.
    over: bool,
}

impl Live {
    fn pending(&self) -> HelpData {
        HelpData::Pending {
            request_id: self.id.clone(),
            stage: self.stands.borrow().stage,
            site: self.site.clone(),
        }
    }
}

/// The operator's sign-in rules as they are now.
pub fn read_rules(path: &Path, loopback: bool, guard: &GuardConfig) -> Result<Rules, String> {
    let shown = path.display();
    let size = std::fs::metadata(path)
        .map_err(|error| format!("cannot read {shown}: {error}"))?
        .len();
    if usize::try_from(size).unwrap_or(usize::MAX) > MAX_RULES_BYTES {
        return Err(format!("{shown} is over {MAX_RULES_BYTES} bytes"));
    }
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
                desks: Mutex::default(),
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
        let beginning = Arc::clone(
            &lock(&self.shared.desks)
                .entry(workspace.clone())
                .or_default()
                .beginning,
        );
        let _one = beginning.lock().await;
        if let Some(live) = self.live(workspace) {
            return Ok(live.pending());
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
        let live = Arc::new(Live {
            id: format!("help-{}-{number}", shared.boot),
            workspace: app.config.initial_workspace().clone(),
            reason,
            message: message.to_owned(),
            site,
            name,
            view: screen.is_none(),
            stands: watch::Sender::new(Stands {
                stage: InputStage::Waiting,
                expires_at_ms: wall_ms().saturating_add(millis(limit)),
                over: false,
            }),
            user: Mutex::default(),
            knocks,
            cancel: Cancel::new(),
            task: Mutex::default(),
        });
        tracing::info!(
            request = live.id, workspace = %live.workspace, site = live.site, view = live.view,
            "a person is asked for"
        );
        let pending = live.pending();
        lock(&shared.desks)
            .entry(live.workspace.clone())
            .or_default()
            .live = Some(Arc::clone(&live));
        let clerk = clerk::Clerk::new(self.clone(), Arc::clone(&live), app, hands, door, screen);
        let task = tokio::spawn(clerk.run(asked, limit));
        *lock(&live.task) = Some(task.abort_handle());
        self.changed(&live);
        Ok(pending)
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
        let live = match self.found(workspace, id) {
            Some(Ok(live)) => live,
            Some(Err(ended)) => return ended,
            None => return Err(unknown(id)),
        };
        let mut stands = live.stands.subscribe();
        let first = *stands.borrow_and_update();
        let changed = stands.wait_for(|now| now.over || now.stage != first.stage);
        tokio::select! {
            _ = tokio::time::timeout(STATUS_WAIT, changed) => {}
            () = cancel.cancelled() => {
                let lost = || ApiError::new(ErrorCode::Cancelled, "the call was cancelled");
                return Err(cancel.stopped().unwrap_or_else(lost));
            }
        }
        match self.found(workspace, id) {
            Some(Ok(live)) => Ok(live.pending()),
            Some(Err(ended)) => ended,
            None => Err(unknown(id)),
        }
    }

    /// Every request that lives, for the app.
    pub fn list(&self) -> Vec<InputRequest> {
        let catalog = Catalog::read(&self.shared.data).unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot read the workspaces' conversations");
            Catalog::default()
        });
        lock(&self.shared.desks)
            .values()
            .filter_map(|desk| desk.live.as_ref())
            .map(|live| {
                let stands = *live.stands.borrow();
                InputRequest {
                    request_id: live.id.clone(),
                    workspace: live.workspace.clone(),
                    thread_id: catalog
                        .get(&live.workspace)
                        .and_then(|spec| spec.thread_id.clone()),
                    reason: live.reason,
                    message: live.message.clone(),
                    site: live.site.clone(),
                    name: live.name.clone(),
                    view: live.view,
                    stage: stands.stage,
                    expires_at_ms: stands.expires_at_ms,
                }
            })
            .collect()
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
        let issued = self
            .shared
            .area
            .issue(door, user, parent)
            .map_err(|error| ApiError::new(ErrorCode::Internal, error.to_string()))?;
        Ok(InputTicketResponse {
            ticket: issued.ticket,
            url: issued.url,
            expires_at_ms: issued.expires_at_ms,
        })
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
        let Some(live) = self.live(workspace) else {
            return;
        };
        if let Some(task) = lock(&live.task).take() {
            task.abort();
        }
        self.finish(&live, Err(closed()));
    }

    fn live(&self, workspace: &WorkspaceId) -> Option<Arc<Live>> {
        lock(&self.shared.desks).get(workspace)?.live.clone()
    }

    fn by_id(&self, id: &str) -> Result<Arc<Live>, ApiError> {
        lock(&self.shared.desks)
            .values()
            .filter_map(|desk| desk.live.as_ref())
            .find(|live| live.id == id)
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::NotFound,
                    "no request of this id is open; it has ended or never was",
                )
            })
    }

    /// The live request of `id`, or how it ended.
    fn found(
        &self,
        workspace: &WorkspaceId,
        id: &str,
    ) -> Option<Result<Arc<Live>, Result<HelpData, ApiError>>> {
        let desks = lock(&self.shared.desks);
        let desk = desks.get(workspace)?;
        if let Some(live) = desk.live.as_ref().filter(|live| live.id == id) {
            return Some(Ok(Arc::clone(live)));
        }
        let ended = desk.ended.iter().find(|(ended, _)| ended == id)?;
        Some(Err(ended.1.clone()))
    }

    /// `live` is over, unless it was already.
    fn finish(&self, live: &Arc<Live>, how: Result<HelpData, ApiError>) {
        {
            let mut desks = lock(&self.shared.desks);
            let desk = desks.entry(live.workspace.clone()).or_default();
            if desk.live.take_if(|open| open.id == live.id).is_none() {
                return;
            }
            desk.ended.push_back((live.id.clone(), how));
            if desk.ended.len() > REMEMBERED {
                desk.ended.pop_front();
            }
        }
        live.stands.send_modify(|stands| stands.over = true);
        self.changed(live);
    }

    fn changed(&self, live: &Live) {
        if let Some(events) = &*lock(&self.shared.tell) {
            events.publish(DaemonEvent::InputChanged {
                request_id: live.id.clone(),
                workspace: live.workspace.clone(),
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

fn unknown(id: &str) -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        format!("this workspace has no request {id}, or forgot it since"),
    )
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
