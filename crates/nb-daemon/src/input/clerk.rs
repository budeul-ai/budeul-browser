//! One request from its beginning to its end.
//!
//! The clerk waits for the person. On a registered sign-in it shows them the fields, has the
//! driver type what they send and submit it once, and looks at what the site does. Anything
//! else they see and use as it is, through the tab's picture, until they give it back; a
//! sign-in goes on that way when the site asks for something no rule knows. However it ends,
//! what the driver typed is cleared first; only then does the agent get the browser back. A tab
//! that cannot be cleared never goes back: the workspace is closed.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use nb_api::Credentials;
use nb_api::control::ControlReason;
use nb_api::tools::{HelpData, InputStage, SiteSeen};
use nb_api::view::{Act, Scene};
use nb_driver::signin::{Cleaned, Entered, NotSent, Rules, Screen, Seen, Signin};
use nb_driver::view::View;
use nb_driver::{Cancel, Driver};
use nb_input::{Ended, Knock, Note, Sees, Shown, Stage, What};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;

use super::{Inputs, Request, Stands, closed, millis};
use crate::control::{Control, PendingHelp, wall_ms};
use crate::http::AppState;

/// How long a person who opened it may do nothing.
const IDLE: Duration = Duration::from_mins(5);
/// How long it lasts once it is open, however often it is opened again.
const OPEN: Duration = Duration::from_mins(15);
/// After this many submissions that the site did not take it ends, before the site locks the
/// account.
const TRIES: u8 = 3;

/// What has the tab: the driver, or a test.
pub(super) trait Hands: Send + 'static {
    fn enter(
        &mut self,
        given: &Credentials,
        cancel: &Cancel,
    ) -> impl Future<Output = Entered> + Send;
    fn approved(&mut self, cancel: &Cancel) -> impl Future<Output = Seen> + Send;
    fn clear_secret(&mut self) -> impl Future<Output = ()> + Send;
    fn clean(&mut self) -> impl Future<Output = Cleaned> + Send;
    /// Looks at the tab anew after it changed under the last try. The screen it shows, when it
    /// is still one that is registered.
    fn look(&mut self, cancel: &Cancel) -> impl Future<Output = Option<Screen>> + Send;
    /// Shows the tab itself in `scene` from now on. `false` when there is none to show.
    fn view(&mut self, scene: watch::Sender<Scene>) -> bool;
    fn act(&mut self, act: Act) -> impl Future<Output = ()> + Send;
    /// What the tab shows when a person is done with it. `None` when no sign-in is known.
    fn now(&mut self) -> impl Future<Output = Option<Seen>> + Send;
}

pub(super) struct Browser {
    pub driver: Driver,
    /// The registered sign-in, when the tab showed one.
    pub signin: Option<(Rules, Signin)>,
    pub view: Option<View>,
}

impl Hands for Browser {
    async fn enter(&mut self, given: &Credentials, cancel: &Cancel) -> Entered {
        match &mut self.signin {
            Some((_, signin)) => signin.enter(given, cancel).await,
            None => Entered::NotSent(NotSent::Gone),
        }
    }

    async fn approved(&mut self, cancel: &Cancel) -> Seen {
        match &mut self.signin {
            Some((_, signin)) => signin.approved(cancel).await,
            None => Seen::Gone,
        }
    }

    async fn clear_secret(&mut self) {
        if let Some((_, signin)) = &mut self.signin {
            signin.clear_secret().await;
        }
    }

    async fn clean(&mut self) -> Cleaned {
        self.view = None;
        match &mut self.signin {
            Some((_, signin)) => signin.clean().await,
            None => Cleaned::Cleared,
        }
    }

    async fn look(&mut self, cancel: &Cancel) -> Option<Screen> {
        let (rules, signin) = self.signin.as_mut()?;
        let (found, screen) = self.driver.signin(rules, cancel).await.ok()?;
        *signin = found;
        Some(screen)
    }

    fn view(&mut self, scene: watch::Sender<Scene>) -> bool {
        self.view = self.driver.view(scene).ok();
        self.view.is_some()
    }

    async fn act(&mut self, act: Act) {
        if let Some(view) = &self.view {
            view.act(act).await;
        }
    }

    async fn now(&mut self) -> Option<Seen> {
        Some(self.signin.as_ref()?.1.now().await)
    }
}

pub(super) struct Clerk<H> {
    inputs: Inputs,
    request: Arc<Request>,
    control: Control,
    /// Closes the workspace.
    quit: Arc<Notify>,
    hands: H,
    door: Doorway,
    asked: Instant,
    /// Submissions the site did not take.
    failed: u8,
    /// Something was submitted or done in the tab: whatever comes next, the site may have
    /// taken it.
    sent: bool,
}

/// The person's side: who is in, what they see, and until when.
struct Doorway {
    knocks: mpsc::Receiver<Knock>,
    shown: watch::Sender<Shown>,
    scene: watch::Sender<Scene>,
    /// The session that was let in last. Others are not heard.
    session: String,
    idle: Instant,
    most: Instant,
    cancel: Cancel,
}

/// What the person did, or their time did to them.
enum Came {
    Values(Credentials),
    Acts(Vec<Act>),
    Done,
    Stop(Stop),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The person ended it.
    Person,
    /// The app ended it.
    App,
    Late,
}

/// How it ends, for the person and for the agent.
enum End {
    Site(SiteSeen),
    /// The person gave the tab back.
    Back(Option<SiteSeen>),
    Stopped(Stop),
}

/// A session outlasts its request for a while: not with the last picture of the tab.
impl Drop for Doorway {
    fn drop(&mut self) {
        self.scene.send_replace(Scene::default());
    }
}

impl Doorway {
    fn show(&self, stage: Stage) {
        self.shown.send_modify(|shown| {
            shown.version += 1;
            shown.stage = stage;
        });
    }

    /// The next thing that matters. `idle` says whether doing nothing for long counts.
    async fn next(&mut self, idle: bool) -> Came {
        loop {
            let due = if idle {
                self.idle.min(self.most)
            } else {
                self.most
            };
            let knock = tokio::select! {
                biased;
                () = self.cancel.cancelled() => return Came::Stop(Stop::App),
                () = tokio::time::sleep_until(due) => return Came::Stop(Stop::Late),
                knock = self.knocks.recv() => knock,
            };
            let Some(Knock { session, what }) = knock else {
                return Came::Stop(Stop::App);
            };
            let theirs = session == self.session;
            let Shown {
                version: now,
                stage,
            } = *self.shown.borrow();
            match what {
                // The same person again, perhaps on another device: their first place is over.
                What::Open { reply, .. } => {
                    self.let_in(session, reply);
                    self.show(stage);
                }
                What::Submit {
                    version,
                    values,
                    reply,
                } => {
                    let asks = matches!(stage, Stage::Login { .. } | Stage::Code { .. });
                    let taken = theirs && asks && version == now;
                    if taken {
                        self.touch();
                        self.show(Stage::Working);
                    }
                    let _ = reply.send(taken);
                    if taken {
                        return Came::Values(values);
                    }
                }
                _ if !theirs => {}
                What::Act(acts) if stage == Stage::View => {
                    self.touch();
                    return Came::Acts(acts);
                }
                What::Done if stage == Stage::View => return Came::Done,
                What::Act(_) | What::Done => {}
                What::Touch => self.touch(),
                What::Close => return Came::Stop(Stop::Person),
            }
        }
    }

    fn let_in(&mut self, session: String, reply: oneshot::Sender<Sees>) {
        let sees = Sees {
            shown: self.shown.subscribe(),
            scene: self.scene.subscribe(),
        };
        if reply.send(sees).is_ok() {
            self.session = session;
            self.touch();
        }
    }

    fn touch(&mut self) {
        self.idle = Instant::now() + IDLE;
    }
}

impl<H: Hands> Clerk<H> {
    pub fn new(
        inputs: Inputs,
        request: Arc<Request>,
        app: &AppState,
        hands: H,
        knocks: mpsc::Receiver<Knock>,
    ) -> Self {
        let now = Instant::now();
        let door = Doorway {
            knocks,
            shown: watch::Sender::new(Shown {
                version: 0,
                stage: Stage::Working,
            }),
            scene: watch::Sender::new(Scene::default()),
            session: String::new(),
            idle: now,
            most: now,
            cancel: request.cancel.clone(),
        };
        Self {
            inputs,
            request,
            control: app.control.clone(),
            quit: Arc::clone(&app.workspace_quit),
            hands,
            door,
            asked: now,
            failed: 0,
            sent: false,
        }
    }

    /// `screen` is the one of the registered sign-in, when the tab shows one.
    pub async fn run(mut self, asked: PendingHelp, limit: Duration, screen: Option<Screen>) {
        let first = screen.map_or(Stage::View, |screen| self.stage(screen, None));
        let Some(user) = self.wait(asked, limit, first).await else {
            return;
        };
        let ended = match screen {
            Some(screen) => self.sign_in(screen).await,
            None => None,
        };
        let end = match ended {
            Some(end) => end,
            None => self.watch().await,
        };
        self.end(end, user).await;
    }

    /// Until somebody opens it: who. They see `first`. `None` when it ended without.
    async fn wait(&mut self, asked: PendingHelp, limit: Duration, first: Stage) -> Option<String> {
        let number = asked.number();
        let cancel = self.request.cancel.clone();
        let helped = self.control.helped(asked, limit, &cancel);
        tokio::pin!(helped);
        loop {
            let knock = tokio::select! {
                biased;
                answer = &mut helped => {
                    // Nobody opened it in time, or somebody took the whole browser instead and
                    // has handed it back, or the app ended it.
                    let waited_ms = millis(self.asked.elapsed());
                    let data = answer.map_or(HelpData::Declined { waited_ms }, |answer| answer.data);
                    tracing::info!(request = self.request.id, "a request ended unopened");
                    self.inputs.finish(&self.request, Ok(data));
                    return None;
                }
                knock = self.door.knocks.recv() => knock?,
            };
            let Knock {
                session,
                what: What::Open { user, reply },
            } = knock
            else {
                continue;
            };
            // Dropping the answer turns them away.
            if let Err(error) = self.control.begin_input(number, &user) {
                tracing::info!(request = self.request.id, %error, "a request could not be opened");
                continue;
            }
            self.door.most = Instant::now() + OPEN;
            self.door.show(first);
            self.door.let_in(session, reply);
            self.request.stands.send_replace(Stands::Live {
                stage: InputStage::Open,
                expires_at_ms: wall_ms() + millis(OPEN),
            });
            self.inputs.changed(&self.request);
            return Some(user);
        }
    }

    /// The fields of one screen after the other. `None` when the site goes on with something
    /// that has none, and the tab itself is shown. What was typed stays until the end then: the
    /// site may still need it, and the agent has the tab only after it is cleared.
    async fn sign_in(&mut self, mut screen: Screen) -> Option<End> {
        loop {
            let seen = if screen == Screen::Approve {
                let cancel = Cancel::new();
                tokio::select! {
                    seen = self.hands.approved(&cancel) => seen,
                    Came::Stop(stop) = self.door.next(false) => return Some(End::Stopped(stop)),
                }
            } else {
                let values = match self.door.next(true).await {
                    Came::Values(values) => values,
                    Came::Stop(stop) => return Some(End::Stopped(stop)),
                    Came::Acts(_) | Came::Done => continue,
                };
                match self.submit(&values).await {
                    Ok(Entered::Sent(seen)) => seen,
                    Ok(Entered::NotSent(why)) => {
                        tracing::info!(request = self.request.id, ?why, "not sent");
                        let note = match why {
                            NotSent::Busy => Note::Busy,
                            NotSent::Changed if self.hands.clean().await == Cleaned::Cleared => {
                                match self.hands.look(&self.request.cancel).await {
                                    Some(now) => screen = now,
                                    None => break,
                                }
                                Note::Unsent
                            }
                            NotSent::Changed | NotSent::Gone | NotSent::Cancelled => {
                                return Some(End::Site(SiteSeen::Unknown));
                            }
                        };
                        self.door.show(self.stage(screen, Some(note)));
                        continue;
                    }
                    Err(stop) => return Some(End::Stopped(stop)),
                }
            };
            let next = match seen {
                Seen::Screen(next) => next,
                Seen::LeftLogin => return Some(End::Site(SiteSeen::LeftLoginPage)),
                Seen::PersonCheck | Seen::Unknown => break,
                Seen::Gone | Seen::Cancelled => return Some(End::Site(SiteSeen::Unknown)),
            };
            // The same screen again is a try that failed, and so is the login after a code.
            let again = next == screen || next == Screen::Login;
            if again {
                self.failed += 1;
                tracing::info!(request = self.request.id, failed = self.failed, "not taken");
                if self.failed >= TRIES {
                    return Some(End::Site(SiteSeen::StillOnLoginPage));
                }
                self.hands.clear_secret().await;
            }
            screen = next;
            self.door
                .show(self.stage(screen, again.then_some(Note::Again)));
        }
        self.door.show(Stage::View);
        None
    }

    /// The tab itself, until the person gives it back.
    async fn watch(&mut self) -> End {
        tracing::info!(request = self.request.id, "showing the tab itself");
        if !self.hands.view(self.door.scene.clone()) {
            return End::Site(SiteSeen::Unknown);
        }
        loop {
            match self.door.next(true).await {
                Came::Acts(acts) => {
                    // Looking around is not doing: they may still turn it down.
                    self.sent |= !acts.iter().all(Act::looks);
                    for act in acts {
                        self.hands.act(act).await;
                    }
                }
                Came::Done => {
                    let site = self.hands.now().await.map(|seen| match seen {
                        Seen::Screen(_) => SiteSeen::StillOnLoginPage,
                        Seen::PersonCheck => SiteSeen::PersonCheck,
                        Seen::LeftLogin => SiteSeen::LeftLoginPage,
                        Seen::Unknown | Seen::Gone | Seen::Cancelled => SiteSeen::Unknown,
                    });
                    return End::Back(site);
                }
                Came::Stop(stop) => return End::Stopped(stop),
                Came::Values(_) => {}
            }
        }
    }

    /// Types and submits once, while the person may still stop it.
    async fn submit(&mut self, values: &Credentials) -> Result<Entered, Stop> {
        let cancel = Cancel::new();
        let entering = self.hands.enter(values, &cancel);
        tokio::pin!(entering);
        let mut stopped = None;
        let entered = loop {
            tokio::select! {
                entered = &mut entering => break entered,
                Came::Stop(stop) = self.door.next(false), if stopped.is_none() => {
                    let _ = cancel.cancel();
                    stopped = Some(stop);
                }
            }
        };
        self.sent |= matches!(entered, Entered::Sent(_));
        stopped.map_or(Ok(entered), Err)
    }

    fn stage(&self, screen: Screen, note: Option<Note>) -> Stage {
        let tries_left = TRIES.saturating_sub(self.failed);
        match screen {
            Screen::Login => Stage::Login { tries_left, note },
            Screen::Code(digits) => Stage::Code {
                min: digits.min,
                max: digits.max,
                tries_left,
                note,
            },
            Screen::Approve => Stage::Approve,
        }
    }

    async fn end(mut self, end: End, by: String) {
        self.door.show(Stage::Working);
        if self.hands.clean().await == Cleaned::Failed {
            tracing::error!(
                request = self.request.id, workspace = %self.request.workspace,
                "what was typed could not be cleared; closing the workspace"
            );
            self.door.show(Stage::Ended { how: Ended::Failed });
            self.inputs.finish(&self.request, Err(closed()));
            self.quit.notify_one();
            return;
        }
        let waited_ms = millis(self.asked.elapsed());
        let handed_back = |by, site| HelpData::HandedBack {
            by,
            waited_ms,
            note: None,
            site,
        };
        let (how, data, reason) = match end {
            End::Site(site) => {
                let how = match site {
                    SiteSeen::LeftLoginPage => Ended::LeftLoginPage,
                    SiteSeen::StillOnLoginPage => Ended::StillOnLoginPage,
                    SiteSeen::PersonCheck | SiteSeen::Unknown => Ended::Unknown,
                };
                (how, handed_back(by, Some(site)), ControlReason::Release)
            }
            End::Back(site) => (Ended::Done, handed_back(by, site), ControlReason::Release),
            End::Stopped(Stop::Late) => {
                let idle_ms = millis(
                    IDLE.saturating_sub(self.door.idle.saturating_duration_since(Instant::now())),
                );
                let data = HelpData::LeftIdle {
                    by,
                    waited_ms,
                    idle_ms,
                };
                (Ended::Expired, data, ControlReason::Idle)
            }
            // The site may have taken what was sent before they stopped.
            End::Stopped(_) if self.sent => (
                Ended::Closed,
                handed_back(by, (!self.request.view).then_some(SiteSeen::Unknown)),
                ControlReason::Release,
            ),
            End::Stopped(Stop::Person) => (
                Ended::Closed,
                HelpData::Declined { waited_ms },
                ControlReason::Release,
            ),
            End::Stopped(Stop::App) => (
                Ended::Closed,
                HelpData::Declined { waited_ms },
                ControlReason::HelpWithdrawn,
            ),
        };
        tracing::info!(request = self.request.id, ?how, "a request ended");
        // The agent has the browser before it can read that it has.
        self.control.end_input(reason);
        self.inputs.finish(&self.request, Ok(data));
        self.door.show(Stage::Ended { how });
    }
}
