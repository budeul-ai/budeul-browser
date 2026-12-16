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
use nb_api::{Secret, TabId};
use nb_cdp::protocol::input::{
    DispatchKeyEvent, DispatchMouseEvent, ImeSetComposition, InsertText, KeyEventType,
    MouseEventType,
};
use nb_cdp::protocol::page::{
    BringToFront, CreateIsolatedWorld, HandleJavaScriptDialog, Navigate, StopLoading,
};
use nb_cdp::protocol::runtime::{CallArgument, CallFunctionOn};
use nb_cdp::protocol::target::{CloseTarget, CreateTarget};
use nb_cdp::{Cdp, CdpError, SessionId};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

pub use rules::{Digits, Limits, MAX_RULES_BYTES, Rules, RulesError, Site};

use crate::keys::{self, Key, Piece};
use crate::model::State;
use crate::wait::{Check, Waited};
use crate::{Cancel, Driver, Inner, address};

const SCRIPT: &str = include_str!("../signin.js");
/// The page's scripts, and the driver's own for the agent, live in other worlds.
const WORLD: &str = "budeul-browser-signin";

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

/// What a person gave for a screen.
pub enum Entry {
    Login { username: Secret, password: Secret },
    Code(Secret),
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
    rule: Value,
    tab: TabId,
    /// The document that holds or held what was typed, until it was confirmed empty.
    typed_into: Option<String>,
    cleared: bool,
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
    screen: String,
    problem: Option<String>,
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
        let deadline = Instant::now() + APPEAR;
        let Ok(tab) = inner.ready_tab(None, cancel).await else {
            return Err(Unsupported::Unreachable);
        };
        let url = {
            let here = |state: &mut State| match state.tabs.get(&tab) {
                Some(tab) if tab.waiting_for().is_some() => Check::Later,
                Some(tab) => Check::Done(Some(tab.url().to_owned())),
                None => Check::Done(None),
            };
            match inner.wait(Some(deadline), cancel, here).await {
                Ok(Waited::Done(Some(url))) => url,
                _ => return Err(Unsupported::Unreachable),
            }
        };
        let site = rules.at(&url).ok_or(Unsupported::NotRegistered)?.clone();
        let rule = serde_json::to_value(&site).map_err(|_| Unsupported::Unrecognized)?;
        let signin = Signin {
            inner: Arc::clone(inner),
            site,
            rule,
            tab,
            typed_into: None,
            cleared: true,
        };
        let mut last = Unsupported::Unreachable;
        loop {
            match signin.look(deadline, cancel).await {
                Ok(look) if look.screen == "person_check" => return Err(Unsupported::PersonCheck),
                Ok(look) => match signin.screen(&look) {
                    Some(screen) => return Ok((signin, screen)),
                    None => last = Unsupported::Unrecognized,
                },
                Err(Halt::Lost) => {}
                Err(_) => return Err(last),
            }
            if Instant::now() + LOOK_EVERY >= deadline || cancel.is_cancelled() {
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

    /// Types `entry` into the page that shows its screen, submits it once, and says what the
    /// tab shows when the site has answered.
    pub async fn enter(&mut self, entry: &Entry, cancel: &Cancel) -> Entered {
        let inner = Arc::clone(&self.inner);
        let Ok(_turn) = tokio::time::timeout(TURN, inner.turn.lock()).await else {
            return Entered::NotSent(NotSent::Busy);
        };
        let begun = match self.type_and_send(entry, cancel).await {
            Ok(begun) => begun,
            Err(why) => {
                tracing::info!(?why, site = self.site.name, "nothing was submitted");
                return Entered::NotSent(why);
            }
        };
        let from = match entry {
            Entry::Login { .. } => "login",
            Entry::Code(_) => "code",
        };
        let seen = self.answer(from, begun, cancel).await;
        tracing::info!(?seen, site = self.site.name, "submitted once");
        Entered::Sent(seen)
    }

    /// Waits for as long as the tab shows the page that waits for a phone.
    pub async fn approved(&mut self, cancel: &Cancel) -> Seen {
        loop {
            match self.answer("approve", Instant::now(), cancel).await {
                Seen::Screen(Screen::Approve) => {}
                seen => return seen,
            }
        }
    }

    /// What the tab shows now that a person is done with it, at one look.
    pub async fn now(&self) -> Seen {
        match self.look(Instant::now() + CLEAR, &Cancel::new()).await {
            Ok(look) => self.seen(&look),
            Err(Halt::Closed) => Seen::Gone,
            Err(_) => Seen::Unknown,
        }
    }

    /// Empties the password or code field before the person tries again.
    pub async fn clear_secret(&mut self) {
        let deadline = Instant::now() + CLEAR;
        let parts = json!(["login.password", "code.field"]);
        if let Err(halt) = self.clear(&parts, deadline).await {
            tracing::debug!(?halt, "the field was not emptied for another try");
        }
    }

    /// Makes sure that nothing in the tab holds what was typed. Never waits for a person and
    /// ends within its own limits.
    pub async fn clean(&mut self) -> Cleaned {
        let cleaned = self.clean_in_steps().await;
        if cleaned != Cleaned::Failed {
            self.cleared = true;
            self.typed_into = None;
        }
        tracing::info!(?cleaned, site = self.site.name, "cleared what was typed");
        cleaned
    }

    async fn clean_in_steps(&mut self) -> Cleaned {
        if self.cleared {
            return Cleaned::Cleared;
        }
        match self.clear(&Value::Null, Instant::now() + CLEAR).await {
            Ok(true) | Err(Halt::Closed) => return Cleaned::Cleared,
            Ok(false) | Err(_) => {}
        }
        if self.blank(Instant::now() + BLANK).await {
            return Cleaned::Blanked;
        }
        if self.replace(Instant::now() + REPLACE).await {
            return Cleaned::Replaced;
        }
        Cleaned::Failed
    }

    fn screen(&self, look: &Look) -> Option<Screen> {
        match look.screen.as_str() {
            "login" => Some(Screen::Login),
            "code" => self
                .site
                .code
                .as_ref()
                .map(|code| Screen::Code(code.digits)),
            "approve" => Some(Screen::Approve),
            _ => None,
        }
    }

    async fn type_and_send(&mut self, entry: &Entry, cancel: &Cancel) -> Result<Instant, NotSent> {
        let deadline = Instant::now() + TYPE;
        self.to_front(deadline, cancel).await?;
        let look = self.look(deadline, cancel).await?;
        let (page, fields): (&str, Vec<(&str, &Secret, bool)>) = match entry {
            Entry::Login { username, password } => (
                "login",
                vec![
                    ("login.username", username, false),
                    ("login.password", password, true),
                ],
            ),
            Entry::Code(code) => ("code", vec![("code.field", code, false)]),
        };
        if look.screen != page {
            return Err(NotSent::Changed);
        }
        let sends_itself = page == "code"
            && self
                .site
                .code
                .as_ref()
                .is_some_and(|code| code.submit.is_empty());
        for (which, value, exactly) in fields {
            let begun = Instant::now();
            self.fill(&look.doc, which, value, deadline, cancel).await?;
            if sends_itself {
                return Ok(begun);
            }
            let holds = json!([look.doc, which, exactly]);
            self.agreed("holds", &holds, deadline, cancel).await?;
        }
        let arm = json!([look.doc, self.rule, page]);
        // A button that comes alive with the last key gets a moment for it.
        let point = loop {
            let told: Told = self.ask("arm", &arm, deadline, cancel).await?;
            match told.problem.as_deref() {
                None => break told,
                Some("disabled" | "covered") if Instant::now() < deadline => {
                    tokio::time::sleep(LOOK_EVERY).await;
                }
                Some(problem) => {
                    tracing::info!(problem, "the page is not ready to be submitted");
                    return Err(NotSent::Changed);
                }
            }
        };
        if cancel.is_cancelled() {
            return Err(NotSent::Cancelled);
        }
        let begun = Instant::now();
        self.click(&point, deadline, cancel).await?;
        Ok(begun)
    }

    async fn fill(
        &mut self,
        doc: &str,
        which: &str,
        value: &Secret,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<(), NotSent> {
        let aim = json!([doc, self.rule, which]);
        let point = self.agreed("aim", &aim, deadline, cancel).await?;
        self.click(&point, deadline, cancel).await?;
        let focus = self
            .agreed("focus", &json!([doc, which]), deadline, cancel)
            .await?;
        // From here the page may hold it, whatever comes of the rest.
        self.typed_into = Some(doc.to_owned());
        self.cleared = false;
        let note = json!([doc, which, value.expose()]);
        self.agreed("note", &note, deadline, cancel).await?;
        if focus.filled {
            self.key(0, &keys::DELETE, deadline, cancel).await?;
        }
        for piece in keys::pieces(value.expose()) {
            if cancel.is_cancelled() {
                return Err(NotSent::Cancelled);
            }
            match piece {
                Piece::Key(modifiers, key) => self.key(modifiers, &key, deadline, cancel).await?,
                Piece::Text(text) => self.insert(text, deadline, cancel).await?,
            }
        }
        Ok(())
    }

    /// Looks until the tab shows the same for a moment, at most for [`ANSWER`].
    async fn answer(&mut self, from: &str, begun: Instant, cancel: &Cancel) -> Seen {
        let deadline = begun.max(Instant::now()) + ANSWER;
        let mut steady: Option<(Look, Instant)> = None;
        loop {
            if cancel.is_cancelled() {
                return Seen::Cancelled;
            }
            let over = Instant::now() >= deadline;
            let look = match self
                .look(deadline.max(Instant::now() + LOOK_EVERY), cancel)
                .await
            {
                Ok(look) => Some(look),
                Err(Halt::Closed) => return Seen::Gone,
                Err(Halt::Cancelled) => return Seen::Cancelled,
                Err(Halt::Lost | Halt::Timeout) => None,
            };
            if let Some(look) = look {
                let same = steady.as_ref().is_some_and(|(before, _)| *before == look);
                if !same {
                    steady = Some((look, Instant::now()));
                }
            } else {
                steady = None;
            }
            if let Some((look, since)) = &steady {
                let unchanged = look.screen == from && self.typed_into.as_ref() == Some(&look.doc);
                // A page that says nothing is waited for while a request of its own runs.
                let thinking = unchanged && !look.leaked && self.waits_since(begun);
                let rested = since.elapsed() >= SAME
                    && (!unchanged || begun.elapsed() >= UNCHANGED)
                    && (look.ready == "complete" || since.elapsed() >= 3 * SAME);
                // The page that waits for a phone stays until it is left.
                let waits = from == "approve" && look.screen == from;
                if over || (rested && !thinking && !waits) {
                    return self.seen(look);
                }
            } else if over {
                return Seen::Unknown;
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    }

    fn seen(&self, look: &Look) -> Seen {
        if look.screen == "person_check" {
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

    async fn look(&self, deadline: Instant, cancel: &Cancel) -> Result<Look, Halt> {
        self.ask("look", &json!([self.rule]), deadline, cancel)
            .await
    }

    /// Asks the page script for something that must hold: a problem is a changed page.
    async fn agreed(
        &self,
        name: &str,
        arguments: &Value,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<Told, NotSent> {
        let told: Told = self.ask(name, arguments, deadline, cancel).await?;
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
        arguments: &Value,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<T, Halt> {
        let there = |state: &mut State| match state.tabs.get(&self.tab) {
            Some(tab) if tab.dialog.is_some() => Check::Done(Some(true)),
            Some(tab) if tab.waiting_for().is_some() => Check::Later,
            Some(_) => Check::Done(Some(false)),
            None => Check::Done(None),
        };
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
        let arguments = [
            CallArgument::Value(json!(name)),
            CallArgument::Value(arguments.clone()),
        ];
        let call = async {
            let world = CreateIsolatedWorld {
                frame_id: &frame,
                world_name: WORLD,
            };
            let world = cdp.call(Some(&session), &world).await?;
            let call = CallFunctionOn {
                function_declaration: SCRIPT,
                object_id: None,
                execution_context_id: Some(world.execution_context_id),
                arguments: &arguments,
                return_by_value: true,
                await_promise: false,
                object_group: None,
            };
            cdp.call(Some(&session), &call).await
        };
        let answer = self.race(deadline, cancel, call).await?;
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

    /// A command of the page, which answers nothing while a dialog is open: an alert that
    /// says the password was wrong is closed, and the command goes on.
    async fn race<T>(
        &self,
        deadline: Instant,
        cancel: &Cancel,
        call: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<T, Halt> {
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

    async fn to_front(&self, deadline: Instant, cancel: &Cancel) -> Result<(), Halt> {
        let (cdp, session, _) = self.where_to()?;
        let call = cdp.call(Some(&session), &BringToFront {});
        self.race(deadline, cancel, call).await?;
        self.inner.lock().front = Some(self.tab);
        Ok(())
    }

    async fn click(&self, at: &Told, deadline: Instant, cancel: &Cancel) -> Result<(), NotSent> {
        let (Some(x), Some(y)) = (at.x, at.y) else {
            return Err(NotSent::Changed);
        };
        let (cdp, session, _) = self.where_to()?;
        let event = |kind, button, buttons, click_count| DispatchMouseEvent {
            kind,
            x,
            y,
            button,
            buttons,
            click_count,
        };
        let moved = event(MouseEventType::MouseMoved, "none", 0, 0);
        let down = event(MouseEventType::MousePressed, "left", 1, 1);
        let up = event(MouseEventType::MouseReleased, "left", 0, 1);
        self.race(deadline, cancel, cdp.call(Some(&session), &moved))
            .await?;
        self.race(deadline, cancel, cdp.call(Some(&session), &down))
            .await?;
        // The release follows the press whatever happens now, and the page may go away on
        // it: a submitted form is no error.
        let released = self
            .race(deadline, &Cancel::new(), cdp.call(Some(&session), &up))
            .await;
        match released {
            Ok(_) | Err(Halt::Lost | Halt::Timeout | Halt::Closed | Halt::Cancelled) => Ok(()),
        }
    }

    async fn key(
        &self,
        modifiers: u8,
        key: &Key,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<(), Halt> {
        let (cdp, session, _) = self.where_to()?;
        let event = |kind, text| DispatchKeyEvent {
            kind,
            modifiers,
            key: &key.key,
            code: &key.code,
            windows_virtual_key_code: key.vk,
            text,
        };
        let down = match key.text.as_deref() {
            Some(text) => event(KeyEventType::KeyDown, Some(text)),
            None => event(KeyEventType::RawKeyDown, None),
        };
        let up = event(KeyEventType::KeyUp, None);
        self.race(deadline, cancel, cdp.call(Some(&session), &down))
            .await?;
        self.race(deadline, &Cancel::new(), cdp.call(Some(&session), &up))
            .await
            .map(|_| ())
    }

    /// Text no US keyboard has keys for, the way an input method commits it.
    async fn insert(&self, text: &str, deadline: Instant, cancel: &Cancel) -> Result<(), Halt> {
        let (cdp, session, _) = self.where_to()?;
        let key = &keys::COMPOSING;
        let event = |kind| DispatchKeyEvent {
            kind,
            modifiers: 0,
            key: &key.key,
            code: &key.code,
            windows_virtual_key_code: key.vk,
            text: None,
        };
        let (down, up) = (event(KeyEventType::RawKeyDown), event(KeyEventType::KeyUp));
        self.race(deadline, cancel, cdp.call(Some(&session), &down))
            .await?;
        if keys::composed(text) {
            let end = i32::try_from(text.encode_utf16().count()).unwrap_or(i32::MAX);
            let compose = ImeSetComposition {
                text,
                selection_start: end,
                selection_end: end,
            };
            self.race(deadline, cancel, cdp.call(Some(&session), &compose))
                .await?;
        }
        self.race(
            deadline,
            cancel,
            cdp.call(Some(&session), &InsertText { text }),
        )
        .await?;
        self.race(deadline, &Cancel::new(), cdp.call(Some(&session), &up))
            .await
            .map(|_| ())
    }

    /// Empties the fields of `parts` (all of them for `null`). Whether the page leaves them
    /// empty. A document that is gone holds nothing.
    async fn clear(&self, parts: &Value, deadline: Instant) -> Result<bool, Halt> {
        let Some(doc) = &self.typed_into else {
            return Ok(true);
        };
        let never = Cancel::new();
        let arguments = json!([doc, parts]);
        while Instant::now() < deadline {
            let told: Told = match self.ask("clear", &arguments, deadline, &never).await {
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
            let told: Told = match self.ask("left", &arguments, deadline, &never).await {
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
    async fn blank(&self, deadline: Instant) -> bool {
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
        if self.race(deadline, &Cancel::new(), go).await.is_err() {
            return false;
        }
        let there = |state: &mut State| match state.tabs.get(&self.tab) {
            Some(tab) if tab.waiting_for().is_none() && tab.url() == address::BLANK => {
                Check::Done(())
            }
            Some(_) => Check::Later,
            None => Check::Done(()),
        };
        let waited = self.inner.wait(Some(deadline), &Cancel::new(), there).await;
        matches!(waited, Ok(Waited::Done(())))
    }

    /// Opens an empty tab and closes this one. Whether this one is gone.
    async fn replace(&self, deadline: Instant) -> bool {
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
        let never = Cancel::new();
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
            inner.wait(Some(deadline), &never, ready).await,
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
            inner.wait(Some(deadline), &never, gone).await,
            Ok(Waited::Done(()))
        )
    }
}
