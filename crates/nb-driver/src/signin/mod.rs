//! Signing in to a site with what a person gives, in the place of their keyboard.
//!
//! The daemon calls this while a person has the browser through an input session: no tool
//! of the agent runs then. It works on registered pages only ([`Rules`]), types into the
//! fields they name with real key events, clicks their button once, and reports which
//! registered screen the tab shows afterwards. It never says that a login succeeded, only
//! what it saw, and it never says what was typed.
//!
//! Before it hands the tab back, [`Signin::clean`] makes sure that no field still holds what
//! was typed: it empties the fields, or else the tab, or else replaces the tab.

mod rules;

use std::sync::Arc;
use std::time::Duration;

use nb_api::tools::DialogKind;
use nb_api::{Credentials, Secret, TabId};
use nb_cdp::protocol::Command;
use nb_cdp::protocol::input::{InsertText, MouseEventType};
use nb_cdp::protocol::page::{BringToFront, HandleJavaScriptDialog, Navigate, StopLoading};
use nb_cdp::protocol::target::{CloseTarget, CreateTarget};
use nb_cdp::{Cdp, CdpError, SessionId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

pub use rules::{Digits, Limits, Rules, RulesError};

use self::rules::Site;
use crate::element::{Point, mouse_event};
use crate::keys::{self, Key, Piece};
use crate::model::State;
use crate::script::Script;
use crate::wait::{Check, Waited};
use crate::{Cancel, Driver, Inner, address};

const SCRIPT: Script = Script {
    world: "budeul-browser-signin",
    source: include_str!("../signin.js"),
    await_promise: false,
};

/// How long a call of the agent that is still running may take to end.
const TURN: Duration = Duration::from_secs(5);
/// How long a page that was just opened may take to show a registered screen.
const APPEAR: Duration = Duration::from_secs(5);
/// How long typing and the click may take.
const TYPE: Duration = Duration::from_secs(20);
/// How long the site may take to answer.
const ANSWER: Duration = Duration::from_secs(15);
/// The earliest a login page that did not change counts as the site's answer.
const UNCHANGED: Duration = Duration::from_secs(2);
/// Two looks this far apart that see the same make it what the tab shows.
const SAME: Duration = Duration::from_millis(700);
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// The same once the tab has waited for the person's phone for a while.
const LOOK_AT_WAITING: Duration = Duration::from_secs(1);
/// The steps of [`Signin::clean`].
const CLEAR: Duration = Duration::from_secs(2);
const BLANK: Duration = Duration::from_secs(5);
const REPLACE: Duration = Duration::from_secs(5);

/// What a registered page asks a person for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Login,
    Code(Digits),
    Approve,
}

/// Why the tab cannot be signed in to this way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
    /// No rule is registered for the address the tab shows.
    NotRegistered,
    /// The address is registered and the page is not what the rule says.
    Unrecognized,
    /// The site wants to see a person.
    PersonCheck,
    /// No tab, or a page that does not answer.
    Unreachable,
}

/// What the tab shows after a submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// A registered screen: the same one again when the site did not take what it got.
    Screen(Screen),
    PersonCheck,
    /// Neither the login page nor another registered one.
    LeftLogin,
    /// The address of the login page, with something else on it.
    Unknown,
    /// The tab or the browser is gone.
    Gone,
    Cancelled,
}

/// Why nothing was submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSent {
    /// A call of the agent did not end in time.
    Busy,
    /// The page changed, or a field did not take the text.
    Changed,
    Gone,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entered {
    NotSent(NotSent),
    Sent(Seen),
}

/// How far [`Signin::clean`] had to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cleaned {
    /// No field holds what was typed.
    Cleared,
    /// The tab shows `about:blank` now.
    Blanked,
    /// The tab was closed and an empty one opened.
    Replaced,
    /// None of it could be confirmed: the workspace must not go back to the agent.
    Failed,
}

/// One tab while a person signs in through it.
pub struct Signin {
    inner: Arc<Inner>,
    site: Site,
    tab: TabId,
    /// The document that holds or held what was typed, until it was confirmed empty.
    typed_into: Option<String>,
}

/// Which page of the rule a document is, as `signin.js` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Page {
    Login,
    Code,
    Approve,
    PersonCheck,
    Other,
}

impl Page {
    /// The page that asks for what `given` is.
    fn asking(given: &Credentials) -> Self {
        match given {
            Credentials::Login { .. } => Self::Login,
            Credentials::Code(_) => Self::Code,
        }
    }
}

/// What [`Signin::look`] read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Look {
    doc: String,
    origin: String,
    path: String,
    ready: String,
    /// A form would have sent the fields in the address, and was stopped.
    leaked: bool,
    page: Page,
}

/// How long a step may take, and what ends it sooner.
#[derive(Clone, Copy)]
struct Within<'a> {
    deadline: Instant,
    cancel: &'a Cancel,
}

impl<'a> Within<'a> {
    fn new(time: Duration, cancel: &'a Cancel) -> Self {
        Self {
            deadline: Instant::now() + time,
            cancel,
        }
    }

    fn over(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

#[derive(Debug, Default, Deserialize)]
struct Told {
    problem: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    #[serde(default)]
    filled: bool,
    #[serde(default)]
    left: u32,
}

impl Told {
    fn point(&self) -> Result<Point, NotSent> {
        match (self.x, self.y) {
            (Some(x), Some(y)) => Ok(Point { x, y }),
            _ => Err(NotSent::Changed),
        }
    }
}

/// Why a command of the page has no answer.
#[derive(Debug)]
enum Halt {
    Closed,
    Cancelled,
    Timeout,
    /// The document went away under the command, or it failed.
    Lost,
}

impl From<Halt> for NotSent {
    fn from(halt: Halt) -> Self {
        match halt {
            Halt::Closed => NotSent::Gone,
            Halt::Cancelled => NotSent::Cancelled,
            Halt::Timeout | Halt::Lost => NotSent::Changed,
        }
    }
}

impl Driver {
    /// Looks at the active tab and returns what signs in to it, when it shows a registered
    /// screen. A page that still draws itself gets a moment. Types nothing.
    pub async fn signin(
        &self,
        rules: &Rules,
        cancel: &Cancel,
    ) -> Result<(Signin, Screen), Unsupported> {
        let inner = &self.inner;
        let within = Within::new(APPEAR, cancel);
        let Ok(tab) = inner.ready_tab(None, cancel).await else {
            return Err(Unsupported::Unreachable);
        };
        let url = {
            let here = |state: &mut State| match state.tabs.get(&tab) {
                Some(tab) if tab.waiting_for().is_some() => Check::Later,
                Some(tab) => Check::Done(Some(tab.url().to_owned())),
                None => Check::Done(None),
            };
            match inner.wait(Some(within.deadline), cancel, here).await {
                Ok(Waited::Done(Some(url))) => url,
                _ => return Err(Unsupported::Unreachable),
            }
        };
        let site = rules.at(&url).ok_or(Unsupported::NotRegistered)?.clone();
        let signin = Signin {
            inner: Arc::clone(inner),
            site,
            tab,
            typed_into: None,
        };
        let mut last = Unsupported::Unreachable;
        loop {
            match signin.look(within).await {
                Ok(look) if look.page == Page::PersonCheck => return Err(Unsupported::PersonCheck),
                Ok(look) => match signin.screen(&look) {
                    Some(screen) => return Ok((signin, screen)),
                    None => last = Unsupported::Unrecognized,
                },
                Err(Halt::Lost) => {}
                Err(_) => return Err(last),
            }
            if Instant::now() + LOOK_EVERY >= within.deadline || cancel.is_cancelled() {
                return Err(last);
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    }
}

impl Signin {
    /// The registered name of the site.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.site.name
    }

    /// The origin of the site's login page.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.site.login.origin
    }

    /// Types what was `given` into the page that asks for it, submits it once, and says what the
    /// tab shows when the site has answered.
    pub async fn enter(&mut self, given: &Credentials, cancel: &Cancel) -> Entered {
        let inner = Arc::clone(&self.inner);
        let Ok(_turn) = tokio::time::timeout(TURN, inner.turn.lock()).await else {
            return Entered::NotSent(NotSent::Busy);
        };
        let begun = match self.type_and_send(given, cancel).await {
            Ok(begun) => begun,
            Err(why) => {
                tracing::info!(?why, site = self.site.name, "nothing was submitted");
                return Entered::NotSent(why);
            }
        };
        let seen = self.answer(Page::asking(given), begun, cancel).await;
        tracing::info!(?seen, site = self.site.name, "submitted once");
        Entered::Sent(seen)
    }

    /// Waits for as long as the tab shows the page that waits for a phone.
    pub async fn approved(&mut self, cancel: &Cancel) -> Seen {
        self.answer(Page::Approve, Instant::now(), cancel).await
    }

    /// What the tab shows now that a person is done with it, at one look.
    pub async fn now(&self) -> Seen {
        match self.look(Within::new(CLEAR, &Cancel::new())).await {
            Ok(look) => self.seen(&look),
            Err(Halt::Closed) => Seen::Gone,
            Err(_) => Seen::Unknown,
        }
    }

    /// Empties the password or code field before the person tries again.
    pub async fn clear_secret(&mut self) {
        let parts = json!(["login.password", "code.field"]);
        if let Err(halt) = self.clear(&parts).await {
            tracing::debug!(?halt, "the field was not emptied for another try");
        }
    }

    /// Makes sure that nothing in the tab holds what was typed. Never waits for a person and
    /// ends within its own limits.
    pub async fn clean(&mut self) -> Cleaned {
        let cleaned = self.clean_in_steps().await;
        if cleaned != Cleaned::Failed {
            self.typed_into = None;
        }
        tracing::info!(?cleaned, site = self.site.name, "cleared what was typed");
        cleaned
    }

    async fn clean_in_steps(&self) -> Cleaned {
        match self.clear(&Value::Null).await {
            Ok(true) | Err(Halt::Closed) => return Cleaned::Cleared,
            Ok(false) | Err(_) => {}
        }
        let never = Cancel::new();
        if self.blank(Within::new(BLANK, &never)).await {
            return Cleaned::Blanked;
        }
        if self.replace(Within::new(REPLACE, &never)).await {
            return Cleaned::Replaced;
        }
        Cleaned::Failed
    }

    fn screen(&self, look: &Look) -> Option<Screen> {
        match look.page {
            Page::Login => Some(Screen::Login),
            Page::Code => {
                let code = self.site.code.as_ref();
                code.map(|code| Screen::Code(code.digits))
            }
            Page::Approve => Some(Screen::Approve),
            Page::PersonCheck | Page::Other => None,
        }
    }

    /// Returns when it was submitted.
    async fn type_and_send(
        &mut self,
        given: &Credentials,
        cancel: &Cancel,
    ) -> Result<Instant, NotSent> {
        let within = Within::new(TYPE, cancel);
        self.to_front(within).await?;
        let page = Page::asking(given);
        let look = self.look(within).await?;
        if look.page != page {
            return Err(NotSent::Changed);
        }
        match given {
            Credentials::Login { username, password } => {
                self.fill(&look.doc, "login.username", username, within)
                    .await?;
                self.holds(&look.doc, "login.username", false, within)
                    .await?;
                self.fill(&look.doc, "login.password", password, within)
                    .await?;
                self.holds(&look.doc, "login.password", true, within)
                    .await?;
            }
            Credentials::Code(code) => {
                let begun = Instant::now();
                self.fill(&look.doc, "code.field", code, within).await?;
                let rule = self.site.code.as_ref();
                if rule.is_some_and(|rule| rule.submit.is_empty()) {
                    // The last digit sent it.
                    return Ok(begun);
                }
                self.holds(&look.doc, "code.field", false, within).await?;
            }
        }
        let button = self.button(&look.doc, page, within).await?;
        if cancel.is_cancelled() {
            return Err(NotSent::Cancelled);
        }
        let begun = Instant::now();
        self.click(button, within).await?;
        Ok(begun)
    }

    async fn fill(
        &mut self,
        doc: &str,
        which: &str,
        value: &Secret,
        within: Within<'_>,
    ) -> Result<(), NotSent> {
        let aim = json!([doc, self.site, which]);
        let field = self.agreed("aim", aim, within).await?.point()?;
        self.click(field, within).await?;
        let focus = self.agreed("focus", json!([doc, which]), within).await?;
        // From here the page may hold it, whatever comes of the rest.
        self.typed_into = Some(doc.to_owned());
        let note = json!([doc, which, value.expose()]);
        self.agreed("note", note, within).await?;
        if focus.filled {
            self.key(0, &keys::DELETE, within).await?;
        }
        for piece in keys::pieces(value.expose()) {
            if within.cancel.is_cancelled() {
                return Err(NotSent::Cancelled);
            }
            match piece {
                Piece::Key(modifiers, key) => self.key(modifiers, &key, within).await?,
                Piece::Text(text) => self.insert(text, within).await?,
            }
        }
        Ok(())
    }

    /// The field has what was typed: exactly, or but for the gaps and case a site changes.
    async fn holds(
        &self,
        doc: &str,
        which: &str,
        exactly: bool,
        within: Within<'_>,
    ) -> Result<(), NotSent> {
        let holds = json!([doc, which, exactly]);
        self.agreed("holds", holds, within).await.map(drop)
    }

    /// Where the button of `page` is. One that comes alive with the last key gets a moment.
    async fn button(&self, doc: &str, page: Page, within: Within<'_>) -> Result<Point, NotSent> {
        loop {
            let arm = json!([doc, self.site, page]);
            let told: Told = self.ask("arm", arm, within).await?;
            match told.problem.as_deref() {
                None => return told.point(),
                Some("disabled" | "covered") if !within.over() => {
                    tokio::time::sleep(LOOK_EVERY).await;
                }
                Some(problem) => {
                    tracing::info!(problem, "the page is not ready to be submitted");
                    return Err(NotSent::Changed);
                }
            }
        }
    }

    /// Looks until the tab shows the same for a moment, at most for [`ANSWER`]. The page that
    /// waits for a phone stays until it is left.
    async fn answer(&self, from: Page, begun: Instant, cancel: &Cancel) -> Seen {
        let mut deadline = Instant::now() + ANSWER;
        let mut steady: Option<(Look, Instant)> = None;
        loop {
            if cancel.is_cancelled() {
                return Seen::Cancelled;
            }
            let over = Instant::now() >= deadline;
            let within = Within {
                deadline: deadline.max(Instant::now() + LOOK_EVERY),
                cancel,
            };
            match self.look(within).await {
                Ok(look) => {
                    if steady.as_ref().is_none_or(|(before, _)| *before != look) {
                        steady = Some((look, Instant::now()));
                    }
                }
                Err(Halt::Closed) => return Seen::Gone,
                Err(Halt::Cancelled) => return Seen::Cancelled,
                Err(Halt::Lost | Halt::Timeout) => steady = None,
            }
            let mut pause = LOOK_EVERY;
            match &steady {
                Some((look, since)) if from == Page::Approve && look.page == from => {
                    deadline = Instant::now() + ANSWER;
                    if since.elapsed() >= 3 * SAME {
                        pause = LOOK_AT_WAITING;
                    }
                }
                Some((look, since)) => {
                    if over || self.answered(look, since.elapsed(), from, begun) {
                        return self.seen(look);
                    }
                }
                None if over => return Seen::Unknown,
                None => {}
            }
            tokio::time::sleep(pause).await;
        }
    }

    /// Whether what the tab has shown for `rested` is the site's answer to what was sent from
    /// the page `from`.
    fn answered(&self, look: &Look, rested: Duration, from: Page, begun: Instant) -> bool {
        let unchanged = look.page == from && self.typed_into.as_ref() == Some(&look.doc);
        // A page that says nothing is waited for while a request of its own runs.
        let thinking = unchanged && !look.leaked && self.waits_since(begun);
        rested >= SAME
            && !thinking
            && (!unchanged || begun.elapsed() >= UNCHANGED)
            && (look.ready == "complete" || rested >= 3 * SAME)
    }

    fn seen(&self, look: &Look) -> Seen {
        if look.page == Page::PersonCheck {
            return Seen::PersonCheck;
        }
        if let Some(screen) = self.screen(look) {
            return Seen::Screen(screen);
        }
        let login = &self.site.login;
        let there = look.origin == login.origin
            && look.path.trim_end_matches('/') == login.path.trim_end_matches('/');
        if there {
            Seen::Unknown
        } else {
            Seen::LeftLogin
        }
    }

    /// Whether the page still waits for an answer it asked for since `begun`.
    fn waits_since(&self, begun: Instant) -> bool {
        let state = self.inner.lock();
        let tab = state.tabs.get(&self.tab);
        tab.is_some_and(|tab| tab.waits_since(begun))
    }

    async fn look(&self, within: Within<'_>) -> Result<Look, Halt> {
        self.ask("look", json!([self.site]), within).await
    }

    /// Asks the page script for something that must hold: a problem is a changed page.
    async fn agreed(
        &self,
        name: &str,
        arguments: Value,
        within: Within<'_>,
    ) -> Result<Told, NotSent> {
        let told: Told = self.ask(name, arguments, within).await?;
        match told.problem.as_deref() {
            None => Ok(told),
            Some(problem) => {
                tracing::info!(name, problem, "the page is not what it was");
                Err(NotSent::Changed)
            }
        }
    }

    /// Runs a function of the page script in the tab's own document, once the tab is not on
    /// its way elsewhere. The arguments may hold what a person typed: errors name only the
    /// function.
    async fn ask<T: for<'de> Deserialize<'de>>(
        &self,
        name: &str,
        arguments: Value,
        within: Within<'_>,
    ) -> Result<T, Halt> {
        let there = |state: &mut State| match state.tabs.get(&self.tab) {
            Some(tab) if tab.dialog.is_some() => Check::Done(Some(true)),
            Some(tab) if tab.waiting_for().is_some() => Check::Later,
            Some(_) => Check::Done(Some(false)),
            None => Check::Done(None),
        };
        let Within { deadline, cancel } = within;
        loop {
            match self.inner.wait(Some(deadline), cancel, there).await {
                Ok(Waited::Done(Some(true))) => self.dismiss_dialog().await?,
                Ok(Waited::Done(Some(false))) => break,
                Ok(Waited::Done(None)) => return Err(Halt::Closed),
                Ok(Waited::TimedOut) => return Err(Halt::Timeout),
                Err(_) => return Err(Halt::Cancelled),
            }
        }
        let (cdp, session, frame) = self.where_to()?;
        let call = SCRIPT.call(&cdp, &session, &frame, name, arguments);
        let answer = self.race(within, call).await?;
        if let Some(wrong) = answer.exception_details {
            // The text of a script error can quote nothing but the script.
            tracing::warn!(name, text = wrong.text, "the sign-in script failed");
            return Err(Halt::Lost);
        }
        let value = answer.result.value.ok_or(Halt::Lost)?;
        serde_json::from_str(value.get()).map_err(|error| {
            tracing::warn!(name, %error, "the sign-in script answered something else");
            Halt::Lost
        })
    }

    fn where_to(&self) -> Result<(Cdp, SessionId, Arc<str>), Halt> {
        let state = self.inner.lock();
        let cdp = state.cdp.clone().ok_or(Halt::Closed)?;
        let tab = state.tabs.get(&self.tab).ok_or(Halt::Closed)?;
        Ok((cdp, tab.session.clone(), Arc::clone(&tab.main)))
    }

    /// Sends one command to the tab and waits for its answer.
    async fn command<C: Command>(
        &self,
        command: &C,
        within: Within<'_>,
    ) -> Result<C::Response, Halt> {
        let (cdp, session, _) = self.where_to()?;
        self.race(within, cdp.call(Some(&session), command)).await
    }

    /// A command of the page, which answers nothing while a dialog is open: an alert that
    /// says the password was wrong is closed, and the command goes on.
    async fn race<T>(
        &self,
        within: Within<'_>,
        call: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<T, Halt> {
        let Within { deadline, cancel } = within;
        tokio::pin!(call);
        loop {
            let stuck = self.inner.wait(Some(deadline), cancel, |state| {
                match state.tabs.get(&self.tab) {
                    None => Check::Done(false),
                    Some(tab) if tab.dialog.is_some() => Check::Done(true),
                    Some(_) => Check::Later,
                }
            });
            tokio::select! {
                biased;
                answer = &mut call => return answer.map_err(|error| match error {
                    CdpError::Closed => Halt::Closed,
                    CdpError::Timeout { .. } => Halt::Timeout,
                    _ => Halt::Lost,
                }),
                waited = stuck => match waited {
                    Ok(Waited::Done(true)) => self.dismiss_dialog().await?,
                    Ok(Waited::Done(false)) => return Err(Halt::Closed),
                    Ok(Waited::TimedOut) => return Err(Halt::Timeout),
                    Err(_) => return Err(Halt::Cancelled),
                },
            }
        }
    }

    /// Closes the dialog the page opened: an alert and the question before leaving the page
    /// are accepted, any other is declined.
    async fn dismiss_dialog(&self) -> Result<(), Halt> {
        let (cdp, session, kind, opened) = {
            let state = self.inner.lock();
            let cdp = state.cdp.clone().ok_or(Halt::Closed)?;
            let tab = state.tabs.get(&self.tab).ok_or(Halt::Closed)?;
            let Some(dialog) = &tab.dialog else {
                return Ok(());
            };
            (cdp, dialog.session.clone(), dialog.open.kind, dialog.opened)
        };
        let answer = HandleJavaScriptDialog {
            accept: matches!(kind, DialogKind::Alert | DialogKind::Beforeunload),
            prompt_text: None,
        };
        if let Err(error) = cdp.call(Some(&session), &answer).await {
            tracing::debug!(%error, "a dialog of the login page was not answered");
        }
        let closed = |state: &mut State| {
            let tab = state.tabs.get(&self.tab);
            let dialog = tab.and_then(|tab| tab.dialog.as_ref());
            if dialog.is_some_and(|dialog| dialog.opened == opened) {
                Check::Later
            } else {
                Check::Done(())
            }
        };
        let deadline = Instant::now() + CLEAR;
        match self
            .inner
            .wait(Some(deadline), &Cancel::new(), closed)
            .await
        {
            Ok(Waited::Done(())) => Ok(()),
            _ => Err(Halt::Timeout),
        }
    }

    async fn to_front(&self, within: Within<'_>) -> Result<(), Halt> {
        self.command(&BringToFront {}, within).await?;
        self.inner.lock().front = Some(self.tab);
        Ok(())
    }

    async fn click(&self, at: Point, within: Within<'_>) -> Result<(), Halt> {
        let moved = mouse_event(at, MouseEventType::MouseMoved, "none", 0, 0);
        let down = mouse_event(at, MouseEventType::MousePressed, "left", 1, 1);
        let up = mouse_event(at, MouseEventType::MouseReleased, "left", 0, 1);
        self.command(&moved, within).await?;
        self.command(&down, within).await?;
        // The release follows the press whatever happens now, and the page may go away on
        // it: a submitted form is no error.
        let _ = self.release(&up, within).await;
        Ok(())
    }

    async fn key(&self, modifiers: u8, key: &Key, within: Within<'_>) -> Result<(), Halt> {
        let (down, up) = key.events(modifiers);
        self.command(&down, within).await?;
        self.release(&up, within).await
    }

    /// Text no US keyboard has keys for, the way an input method commits it.
    async fn insert(&self, text: &str, within: Within<'_>) -> Result<(), Halt> {
        let (down, up) = keys::COMPOSING.events(0);
        self.command(&down, within).await?;
        if let Some(compose) = keys::composition(text) {
            self.command(&compose, within).await?;
        }
        self.command(&InsertText { text }, within).await?;
        self.release(&up, within).await
    }

    /// Lets go of what is pressed, also when the person has stopped it.
    async fn release<C: Command>(&self, up: &C, within: Within<'_>) -> Result<(), Halt> {
        let within = Within {
            cancel: &Cancel::new(),
            ..within
        };
        self.command(up, within).await.map(drop)
    }

    /// Empties the fields of `parts` (all of them for `null`). Whether the page leaves them
    /// empty. A document that is gone holds nothing.
    async fn clear(&self, parts: &Value) -> Result<bool, Halt> {
        let Some(doc) = &self.typed_into else {
            return Ok(true);
        };
        let never = Cancel::new();
        let within = Within::new(CLEAR, &never);
        while !within.over() {
            let told: Told = match self.ask("clear", json!([doc, parts]), within).await {
                // The next look finds the document that took its place.
                Err(Halt::Lost) => {
                    tokio::time::sleep(LOOK_EVERY).await;
                    continue;
                }
                told => told?,
            };
            if told.problem.as_deref() == Some("gone") {
                return Ok(true);
            }
            // A page that keeps its fields in script may write them again.
            tokio::time::sleep(LOOK_EVERY / 2).await;
            let told: Told = match self.ask("left", json!([doc, parts]), within).await {
                Err(Halt::Lost) => continue,
                told => told?,
            };
            if told.problem.as_deref() == Some("gone") || told.left == 0 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Sends the tab to the empty page. Whether it is there.
    async fn blank(&self, within: Within<'_>) -> bool {
        let Ok((cdp, session, _)) = self.where_to() else {
            return true;
        };
        let _ = cdp.send(Some(&session), &StopLoading {});
        let go = cdp.call(
            Some(&session),
            &Navigate {
                url: address::BLANK,
            },
        );
        if self.race(within, go).await.is_err() {
            return false;
        }
        let there = |state: &mut State| match state.tabs.get(&self.tab) {
            Some(tab) if tab.waiting_for().is_none() && tab.url() == address::BLANK => {
                Check::Done(())
            }
            Some(_) => Check::Later,
            None => Check::Done(()),
        };
        let Within { deadline, cancel } = within;
        let waited = self.inner.wait(Some(deadline), cancel, there).await;
        matches!(waited, Ok(Waited::Done(())))
    }

    /// Opens an empty tab and closes this one. Whether this one is gone.
    async fn replace(&self, within: Within<'_>) -> bool {
        let Within { deadline, cancel } = within;
        let inner = &self.inner;
        let (cdp, target) = {
            let mut state = inner.lock();
            let Some(cdp) = state.cdp.clone() else {
                return true;
            };
            let Some(tab) = state.tabs.get(&self.tab) else {
                return true;
            };
            let target = tab.target.clone();
            state.opening();
            (cdp, target)
        };
        // First the new one: the last tab of a workspace takes the workspace with it.
        let created = tokio::time::timeout_at(
            deadline,
            cdp.call(
                None,
                &CreateTarget {
                    url: address::BLANK,
                },
            ),
        )
        .await;
        let created = created.ok().and_then(Result::ok);
        let id = created.as_ref().map(|created| created.target_id.as_str());
        inner.lock().opened(id);
        let Some(id) = id else {
            return false;
        };
        let ready = |state: &mut State| match state.tab_of_target(id) {
            Some(tab) if state.tabs.get(&tab).is_some_and(|tab| tab.ready) => {
                state.active = Some(tab);
                state.front = Some(tab);
                Check::Done(())
            }
            _ => Check::Later,
        };
        if !matches!(
            inner.wait(Some(deadline), cancel, ready).await,
            Ok(Waited::Done(()))
        ) {
            return false;
        }
        let close = CloseTarget { target_id: &target };
        let closed = tokio::time::timeout_at(deadline, cdp.call(None, &close)).await;
        if !matches!(closed, Ok(Ok(_))) {
            return false;
        }
        let gone = |state: &mut State| {
            if state.tabs.contains_key(&self.tab) {
                Check::Later
            } else {
                Check::Done(())
            }
        };
        matches!(
            inner.wait(Some(deadline), cancel, gone).await,
            Ok(Waited::Done(()))
        )
    }
}
