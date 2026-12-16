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

use nb_api::control::ControlReason;
use nb_api::tools::{HelpData, InputStage, SiteSeen};
use nb_api::view::{Act, Scene};
use nb_driver::signin::{Cleaned, Entered, Entry, NotSent, Rules, Screen, Seen, Signin};
use nb_driver::view::View;
use nb_driver::{Cancel, Driver};
use nb_input::{Ended, Entry as Sees, Knock, Note, Shown, Stage, Values};
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;

use super::{Inputs, Live, Stands, closed, millis};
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
    fn enter(&mut self, entry: &Entry, cancel: &Cancel) -> impl Future<Output = Entered> + Send;
    fn approved(&mut self, cancel: &Cancel) -> impl Future<Output = Seen> + Send;
    fn clear_secret(&mut self) -> impl Future<Output = ()> + Send;
    fn clean(&mut self) -> impl Future<Output = Cleaned> + Send;
    /// Looks at the tab anew after it changed under the last try. The screen it shows, when it
    /// is still one that is registered.
    fn look(&mut self, cancel: &Cancel) -> impl Future<Output = Option<Screen>> + Send;
    /// Shows the tab itself from now on. `None` when there is none to show.
    fn view(&mut self) -> Option<watch::Receiver<Scene>>;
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
    async fn enter(&mut self, entry: &Entry, cancel: &Cancel) -> Entered {
        match &mut self.signin {
            Some((_, signin)) => signin.enter(entry, cancel).await,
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

    fn view(&mut self) -> Option<watch::Receiver<Scene>> {
        let view = self.driver.view().ok()?;
        let scenes = view.scenes();
        self.view = Some(view);
        Some(scenes)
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
    live: Arc<Live>,
    control: Control,
    /// Closes the workspace.
    quit: Arc<Notify>,
    hands: H,
    /// The fields to show, or the tab itself.
    screen: Option<Screen>,
    /// It began on a registered sign-in.
    registered: bool,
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
    Values(Values),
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
            match knock {
                // The same person again, perhaps on another device: their first place is over.
                Some(Knock::Open { session, reply, .. }) => {
                    self.let_in(session, reply);
                    let stage = self.shown.borrow().stage;
                    self.show(stage);
                }
                Some(Knock::Submit {
                    session,
                    version,
                    values,
                    reply,
                }) => {
                    let asks = matches!(
                        self.shown.borrow().stage,
                        Stage::Login { .. } | Stage::Code { .. }
                    );
                    let now = self.shown.borrow().version;
                    if session == self.session && version == now && asks {
                        self.touch();
                        self.show(Stage::Working);
                        let _ = reply.send(true);
                        return Came::Values(values);
                    }
                    let _ = reply.send(false);
                }
                Some(Knock::Act { session, acts }) if session == self.session => {
                    if self.shown.borrow().stage == Stage::View {
                        self.touch();
                        return Came::Acts(acts);
                    }
                }
                Some(Knock::Done { session }) if session == self.session => {
                    if self.shown.borrow().stage == Stage::View {
                        return Came::Done;
                    }
                }
                Some(Knock::Touch { session }) if session == self.session => self.touch(),
                Some(Knock::Close { session }) if session == self.session => {
                    return Came::Stop(Stop::Person);
                }
                Some(
                    Knock::Act { .. }
                    | Knock::Done { .. }
                    | Knock::Touch { .. }
                    | Knock::Close { .. },
                ) => {}
                None => return Came::Stop(Stop::App),
            }
        }
    }

    fn let_in(&mut self, session: String, reply: tokio::sync::oneshot::Sender<Sees>) {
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
        live: Arc<Live>,
        app: &AppState,
        hands: H,
        knocks: mpsc::Receiver<Knock>,
        screen: Option<Screen>,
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
            cancel: live.cancel.clone(),
        };
        Self {
            inputs,
            live,
            control: app.control.clone(),
            quit: Arc::clone(&app.workspace_quit),
            hands,
            registered: screen.is_some(),
            screen,
            door,
            asked: now,
            failed: 0,
            sent: false,
        }
    }

    pub async fn run(mut self, asked: PendingHelp, limit: Duration) {
        if let Some(user) = self.wait(asked, limit).await {
            let end = self.serve().await;
            self.end(end, user).await;
        }
    }

    /// Until somebody opens it: who. `None` when it ended without.
    async fn wait(&mut self, asked: PendingHelp, limit: Duration) -> Option<String> {
        let number = asked.number();
        let cancel = self.live.cancel.clone();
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
                    tracing::info!(request = self.live.id, "a request ended unopened");
                    self.door.show(Stage::Ended { how: Ended::Expired });
                    self.inputs.finish(&self.live, Ok(data));
                    return None;
                }
                knock = self.door.knocks.recv() => knock?,
            };
            let Knock::Open {
                session,
                user,
                reply,
            } = knock
            else {
                continue;
            };
            // Dropping the answer turns them away.
            if let Err(error) = self.control.begin_input(number, &user) {
                tracing::info!(request = self.live.id, %error, "a request could not be opened");
                continue;
            }
            self.door.most = Instant::now() + OPEN;
            // The tab itself is shown once its pictures come; see `watch`.
            if self.screen.is_some() {
                self.show(None);
            }
            self.door.let_in(session, reply);
            self.live.stands.send_replace(Stands {
                stage: InputStage::Open,
                expires_at_ms: wall_ms() + millis(OPEN),
                over: false,
            });
            self.inputs.changed(&self.live);
            return Some(user);
        }
    }

    /// Screens and submissions until it ends.
    async fn serve(&mut self) -> End {
        loop {
            let Some(screen) = self.screen else {
                return self.watch().await;
            };
            let seen = if screen == Screen::Approve {
                let cancel = Cancel::new();
                tokio::select! {
                    seen = self.hands.approved(&cancel) => seen,
                    came = self.door.next(false) => match came {
                        Came::Stop(stop) => return End::Stopped(stop),
                        _ => continue,
                    },
                }
            } else {
                let values = match self.door.next(true).await {
                    Came::Values(values) => values,
                    Came::Stop(stop) => return End::Stopped(stop),
                    Came::Acts(_) | Came::Done => continue,
                };
                match self.submit(values).await {
                    Ok(Entered::Sent(seen)) => {
                        self.sent = true;
                        seen
                    }
                    Ok(Entered::NotSent(why)) => match self.unsent(why).await {
                        Some(end) => return end,
                        None => continue,
                    },
                    Err(stop) => return End::Stopped(stop),
                }
            };
            match seen {
                Seen::Screen(next) if next == screen => {
                    self.failed += 1;
                    tracing::info!(request = self.live.id, failed = self.failed, "not taken");
                    if self.failed >= TRIES {
                        return End::Site(SiteSeen::StillOnLoginPage);
                    }
                    self.hands.clear_secret().await;
                    self.show(Some(Note::Again));
                }
                Seen::Screen(next) => {
                    // Back to the login after a code or an approval is a try that failed.
                    let back = next == Screen::Login;
                    self.screen = Some(next);
                    if back {
                        self.failed += 1;
                        if self.failed >= TRIES {
                            return End::Site(SiteSeen::StillOnLoginPage);
                        }
                    }
                    self.show(back.then_some(Note::Again));
                }
                Seen::LeftLogin => return End::Site(SiteSeen::LeftLoginPage),
                // The site asks for something else. What was typed stays: the site may still
                // need it, and the agent has the tab only after it is cleared.
                Seen::PersonCheck | Seen::Unknown => {
                    tracing::info!(request = self.live.id, ?seen, "showing the tab itself");
                    self.screen = None;
                }
                Seen::Gone | Seen::Cancelled => return End::Site(SiteSeen::Unknown),
            }
        }
    }

    /// The tab itself, until the person gives it back.
    async fn watch(&mut self) -> End {
        self.door.show(Stage::Working);
        let Some(mut scenes) = self.hands.view() else {
            return End::Site(SiteSeen::Unknown);
        };
        self.door
            .scene
            .send_replace(scenes.borrow_and_update().clone());
        self.door.show(Stage::View);
        loop {
            let came = tokio::select! {
                changed = scenes.changed() => {
                    if changed.is_err() {
                        // The browser is gone; the workspace closes and ends the request.
                        return End::Site(SiteSeen::Unknown);
                    }
                    self.door.scene.send_replace(scenes.borrow_and_update().clone());
                    continue;
                }
                came = self.door.next(true) => came,
            };
            match came {
                Came::Acts(acts) => {
                    // Looking around is not doing: they may still turn it down.
                    self.sent |= acts.iter().any(|act| {
                        !matches!(act, Act::Move { .. } | Act::Wheel { .. } | Act::Tab { .. })
                    });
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
    async fn submit(&mut self, values: Values) -> Result<Entered, Stop> {
        let entry = match values {
            Values::Login { username, password } => Entry::Login { username, password },
            Values::Code(code) => Entry::Code(code),
        };
        let cancel = Cancel::new();
        let entering = self.hands.enter(&entry, &cancel);
        tokio::pin!(entering);
        let mut stopped = None;
        let entered = loop {
            tokio::select! {
                entered = &mut entering => break entered,
                came = self.door.next(false), if stopped.is_none() => {
                    if let Came::Stop(stop) = came {
                        let _ = cancel.cancel();
                        stopped = Some(stop);
                    }
                }
            }
        };
        match stopped {
            None => Ok(entered),
            Some(stop) => {
                self.sent |= matches!(entered, Entered::Sent(_));
                Err(stop)
            }
        }
    }

    /// Nothing was submitted. The person may try again when the tab still shows a screen.
    async fn unsent(&mut self, why: NotSent) -> Option<End> {
        tracing::info!(request = self.live.id, ?why, "not sent");
        match why {
            NotSent::Busy => self.show(Some(Note::Busy)),
            NotSent::Changed => {
                if self.hands.clean().await != Cleaned::Cleared {
                    return Some(End::Site(SiteSeen::Unknown));
                }
                self.screen = self.hands.look(&self.live.cancel).await;
                // Without a registered screen the tab itself is next; see `serve`.
                if self.screen.is_some() {
                    self.show(Some(Note::Unsent));
                }
            }
            NotSent::Gone | NotSent::Cancelled => return Some(End::Site(SiteSeen::Unknown)),
        }
        None
    }

    fn show(&self, note: Option<Note>) {
        self.door.show(self.stage(note));
    }

    fn stage(&self, note: Option<Note>) -> Stage {
        let tries_left = TRIES.saturating_sub(self.failed);
        match self.screen {
            None => Stage::View,
            Some(Screen::Login) => Stage::Login { tries_left, note },
            Some(Screen::Code(digits)) => Stage::Code {
                min: digits.min,
                max: digits.max,
                tries_left,
                note,
            },
            Some(Screen::Approve) => Stage::Approve,
        }
    }

    async fn end(mut self, end: End, by: String) {
        self.door.show(Stage::Working);
        if self.hands.clean().await == Cleaned::Failed {
            tracing::error!(
                request = self.live.id, workspace = %self.live.workspace,
                "what was typed could not be cleared; closing the workspace"
            );
            self.door.show(Stage::Ended { how: Ended::Failed });
            self.inputs.finish(&self.live, Err(closed()));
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
                handed_back(by, self.registered.then_some(SiteSeen::Unknown)),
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
        tracing::info!(request = self.live.id, ?how, "a request ended");
        // The agent has the browser before it can read that it has.
        self.control.end_input(reason);
        self.inputs.finish(&self.live, Ok(data));
        self.door.show(Stage::Ended { how });
    }
}
