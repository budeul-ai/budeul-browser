//! Human input from the desktop workspace. Requests refer to a displayed tab and never
//! address a Chromium session directly. Neither typed text nor keys go through an agent act.

mod native;
#[cfg(test)]
mod transitions;
mod typing;

pub(crate) use native::Activity;
pub use native::{NativeDesktop, NativeTab};

use nb_api::control::{ControlState, TabSummary};
use nb_api::tools::DialogKind;
use nb_api::{ApiError, ErrorCode, PageText, TabId};
use nb_cdp::protocol::Command;
use nb_cdp::protocol::emulation::SetDeviceMetricsOverride;
use nb_cdp::protocol::input::{DispatchKeyEvent, DispatchMouseEvent, KeyEventType, MouseEventType};
use nb_cdp::protocol::page::{
    BringToFront, GetLayoutMetrics, GetNavigationHistory, HandleJavaScriptDialog, Navigate,
    NavigateToHistoryEntry, Reload,
};
use nb_cdp::protocol::target::{CloseTarget, CreateTarget};
use nb_cdp::{Cdp, SessionId};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::{
    Cancel, Driver, People, TAB_WAIT, address, cdp_error, keys,
    model::Dialog,
    snapshot::tab_gone,
    wait::{self, Check},
};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopMouseKind {
    Down,
    Up,
    Move,
}

/// The workspace answers only the dialog it has actually shown.
#[derive(Serialize)]
pub struct DesktopDialog {
    pub id: u64,
    pub kind: DialogKind,
    pub message: String,
}

impl From<&Dialog> for DesktopDialog {
    fn from(value: &Dialog) -> Self {
        Self {
            id: value.opened,
            kind: value.open.kind,
            message: PageText(&value.open.message).to_string(),
        }
    }
}

/// Only the native workspace's input operations. Avoid Debug on input carrying private text.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum DesktopInput {
    Dialog {
        tab: TabId,
        id: u64,
        accept: bool,
        text: Option<String>,
    },
    Resize {
        tab: TabId,
        width: u32,
        height: u32,
    },
    Navigate {
        tab: TabId,
        url: String,
    },
    Back {
        tab: TabId,
    },
    Forward {
        tab: TabId,
    },
    Reload {
        tab: TabId,
    },
    New {
        tab: TabId,
    },
    Focus {
        tab: TabId,
        target: TabId,
    },
    Close {
        tab: TabId,
        target: TabId,
    },
    Mouse {
        tab: TabId,
        kind: DesktopMouseKind,
        x: f64,
        y: f64,
        buttons: u8,
        count: u8,
    },
    Scroll {
        tab: TabId,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Text {
        tab: TabId,
        text: String,
    },
    Key {
        tab: TabId,
        key: String,
        modifiers: u8,
    },
}

impl DesktopInput {
    /// The tab shown when the user issued this input.
    #[must_use]
    pub fn tab(&self) -> TabId {
        match self {
            Self::Dialog { tab, .. }
            | Self::Resize { tab, .. }
            | Self::Navigate { tab, .. }
            | Self::Back { tab }
            | Self::Forward { tab }
            | Self::Reload { tab }
            | Self::New { tab }
            | Self::Focus { tab, .. }
            | Self::Close { tab, .. }
            | Self::Mouse { tab, .. }
            | Self::Scroll { tab, .. }
            | Self::Text { tab, .. }
            | Self::Key { tab, .. } => *tab,
        }
    }
}

fn desktop_start_ready(tab: &crate::model::Tab, native: bool) -> bool {
    let Some(frame) = tab.main_frame() else {
        return false;
    };
    tab.ready
        && !frame.pending
        && !frame.loader.is_empty()
        && if native {
            frame.url == address::BLANK
        } else {
            TabSummary::is_new_tab_url(&frame.url)
        }
}

fn changed() -> ApiError {
    ApiError::new(
        ErrorCode::WrongState,
        "the workspace no longer shows this tab",
    )
}

impl Driver {
    /// A navigation can replace a document without changing its tab or even its URL.
    #[must_use]
    pub fn desktop_document(&self, tab: TabId) -> Option<u64> {
        let state = self.inner.lock();
        if !self.inner.options.desktop || state.active != Some(tab) {
            return None;
        }
        Some(state.tabs.get(&tab)?.main_frame()?.doc)
    }

    /// A user-requested overview can only show the active page of a profile.
    /// Omit private, unready, and non-web content even when tracing is turned off.
    #[must_use]
    pub fn desktop_preview_target(&self) -> Option<(TabId, u64)> {
        if !self.inner.options.desktop || self.inner.policy.control() != ControlState::Agent {
            return None;
        }
        let state = self.inner.lock();
        let tab = state.tabs.get(&state.active?)?;
        let url = tab.url();
        if !tab.ready
            || !(url.starts_with("http://") || url.starts_with("https://"))
            || tab.dialog.is_some()
            || tab.person_typed
            || tab
                .frames
                .values()
                .any(|frame| self.inner.policy.no_pictures_of(&frame.url))
        {
            return None;
        }
        Some((tab.id, tab.main_frame()?.doc))
    }

    fn desktop_session(
        &self,
        tab: TabId,
        document: Option<u64>,
    ) -> Result<(Cdp, SessionId), ApiError> {
        if !self.inner.options.desktop {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                "desktop mode is disabled",
            ));
        }
        let state = self.inner.lock();
        if state.active != Some(tab) {
            return Err(changed());
        }
        let cdp = state.cdp.clone().ok_or_else(wait::browser_gone)?;
        let page = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
        if document.is_some_and(|doc| page.main_frame().is_none_or(|frame| frame.doc != doc)) {
            return Err(ApiError::new(
                ErrorCode::WrongState,
                "the workspace page has changed",
            ));
        }
        Ok((cdp, page.session.clone()))
    }

    fn check_human(&self, people: People) -> Result<(), ApiError> {
        if self.inner.policy.control() == ControlState::Human
            && people == self.inner.policy.people()
        {
            Ok(())
        } else {
            Err(ApiError::new(
                ErrorCode::WrongState,
                "take control of the browser first",
            ))
        }
    }

    /// A page dialog prevents Chromium from rendering the next workspace frame.
    #[must_use]
    pub fn desktop_dialog(&self, tab: TabId) -> Option<DesktopDialog> {
        let state = self.inner.lock();
        if !self.inner.options.desktop || state.active != Some(tab) {
            return None;
        }
        state
            .tabs
            .get(&tab)?
            .dialog
            .as_ref()
            .map(DesktopDialog::from)
    }

    /// An input can open a dialog and block its own acknowledgement.
    pub async fn wait_desktop_dialog(&self, tab: TabId) -> Option<DesktopDialog> {
        self.wait_desktop_change(tab, None).await
    }

    /// Stops a pending capture as soon as this frame is obsolete. A dialog is
    /// returned only if it belongs to the document the caller is still viewing.
    pub async fn wait_desktop_frame_change(
        &self,
        tab: TabId,
        document: u64,
        url: &str,
    ) -> Option<DesktopDialog> {
        self.wait_desktop_change(tab, Some((document, url))).await
    }

    async fn wait_desktop_change(
        &self,
        tab: TabId,
        expected: Option<(u64, &str)>,
    ) -> Option<DesktopDialog> {
        if !self.inner.options.desktop {
            return None;
        }
        self.inner
            .until(None, &Cancel::new(), |state| {
                let Some(page) = state.tabs.get(&tab).filter(|_| state.active == Some(tab)) else {
                    return Check::Done(None);
                };
                if expected.is_some_and(|(doc, url)| {
                    page.main_frame()
                        .is_none_or(|frame| frame.doc != doc || frame.url != url)
                }) {
                    return Check::Done(None);
                }
                match &page.dialog {
                    Some(dialog) => Check::Done(Some(DesktopDialog::from(dialog))),
                    None => Check::Later,
                }
            })
            .await
            .ok()
            .flatten()
            .flatten()
    }

    async fn answer_desktop_dialog(
        &self,
        cdp: &Cdp,
        tab: TabId,
        id: u64,
        accept: bool,
        text: Option<&str>,
    ) -> Result<(), ApiError> {
        let dialog = {
            let state = self.inner.lock();
            state
                .tabs
                .get(&tab)
                .and_then(|page| page.dialog.as_ref())
                .filter(|dialog| state.active == Some(tab) && dialog.opened == id)
                .cloned()
                .ok_or_else(|| {
                    ApiError::new(ErrorCode::WrongState, "the displayed dialog has changed")
                })?
        };
        if text.is_some_and(|text| {
            !accept
                || dialog.open.kind != DialogKind::Prompt
                || text.len() > 65_536
                || text.contains('\0')
        }) {
            return Err(ApiError::invalid_argument(
                "text is only valid when accepting a prompt",
            ));
        }
        cdp.call(
            Some(&dialog.session),
            &HandleJavaScriptDialog {
                accept,
                prompt_text: text,
            },
        )
        .await
        .map_err(cdp_error)?;
        self.inner
            .until(
                Some(Instant::now() + TAB_WAIT),
                &Cancel::new(),
                |state| match state.tabs.get(&tab).and_then(|page| page.dialog.as_ref()) {
                    Some(dialog) if dialog.opened == id => Check::Later,
                    _ => Check::Done(()),
                },
            )
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::Timeout, "the dialog did not close"))
    }

    /// The visible area in CSS pixels can differ from the size of the headless window.
    pub async fn desktop_viewport(&self, tab: TabId) -> Result<(u32, u32), ApiError> {
        let (cdp, session) = self.desktop_session(tab, None)?;
        let metrics = cdp
            .call(Some(&session), &GetLayoutMetrics {})
            .await
            .map_err(cdp_error)?;
        let visible = metrics
            .css_visual_viewport
            .unwrap_or(metrics.css_layout_viewport);
        let size = |n: f64| {
            if !(1.0..=65536.0).contains(&n) {
                return Err(ApiError::new(
                    ErrorCode::NotVisible,
                    "the tab has no visible viewport",
                ));
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "bounded above and below"
            )]
            Ok(n.round() as u32)
        };
        Ok((size(visible.client_width)?, size(visible.client_height)?))
    }

    /// Send one local input in order with all other inputs and agent calls. Recheck ownership
    /// after waiting for another call, a viewport, history entries or a newly created tab.
    /// Only a successful New Tab returns an ID. It comes from the created CDP target,
    /// so an address typed while waiting can never be assigned to a different tab.
    pub async fn desktop_input(
        &self,
        input: DesktopInput,
        document: u64,
    ) -> Result<Option<TabId>, ApiError> {
        self.desktop_input_checked(input, document, None).await
    }

    /// A native shell request names the human turn in its last workspace
    /// snapshot. Revalidate it after acquiring the shared driver queue.
    pub async fn desktop_input_checked(
        &self,
        input: DesktopInput,
        document: u64,
        expected: Option<u32>,
    ) -> Result<Option<TabId>, ApiError> {
        let people = self.inner.policy.people();
        self.check_human(people)?;
        if self.inner.options.native && !input.native_command() {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                "the native view receives page input directly",
            ));
        }
        let _turn = self.inner.turn.lock().await;
        if expected.is_some_and(|turn| self.inner.policy.people().takes != turn) {
            return Err(ApiError::new(
                ErrorCode::WrongState,
                "the control turn changed",
            ));
        }
        let tab = input.tab();
        let (cdp, session) = self.desktop_session(tab, Some(document))?;
        self.check_human(people)?;
        // A workspace overview can be requested immediately after hand-back,
        // before the next agent call has marked this document as private.
        if matches!(
            &input,
            DesktopInput::Text { .. }
                | DesktopInput::Key { .. }
                | DesktopInput::Dialog { text: Some(_), .. }
        ) && let Some(page) = self.inner.lock().tabs.get_mut(&tab)
        {
            page.person_typed = true;
        }
        if let DesktopInput::Dialog {
            id, accept, text, ..
        } = input
        {
            return self
                .answer_desktop_dialog(&cdp, tab, id, accept, text.as_deref())
                .await
                .map(|()| None);
        }
        if self.desktop_dialog(tab).is_some() {
            return Err(ApiError::new(
                ErrorCode::DialogOpen,
                "answer the page dialog first",
            ));
        }
        // Mouse and keyboard events that open a dialog may not get their CDP
        // acknowledgement until it is closed. Their effect has already happened.
        tokio::select! {
            result = self.dispatch_desktop(input, &cdp, &session, people, document) => result,
            Some(_) = self.wait_desktop_dialog(tab) => Ok(None),
        }
    }

    async fn dispatch_desktop(
        &self,
        input: DesktopInput,
        cdp: &Cdp,
        session: &SessionId,
        people: People,
        document: u64,
    ) -> Result<Option<TabId>, ApiError> {
        use DesktopInput as Op;
        let tab = input.tab();
        let to = Some(session);
        match input {
            Op::Resize { width, height, .. } => {
                if !(360..=2560).contains(&width) || !(240..=1600).contains(&height) {
                    return Err(ApiError::invalid_argument("invalid workspace dimensions"));
                }
                let size = SetDeviceMetricsOverride {
                    width,
                    height,
                    device_scale_factor: 1.0,
                    mobile: false,
                };
                cdp.call(to, &size).await.map_err(cdp_error)?;
            }
            Op::Navigate { url, .. } => {
                if url.len() > 16_384 {
                    return Err(ApiError::invalid_argument("the address is too long"));
                }
                let url = self
                    .inner
                    .options
                    .intranet
                    .check(&url, self.inner.options.allow_loopback)?;
                let loaded = cdp
                    .call(to, &Navigate { url: &url })
                    .await
                    .map_err(cdp_error)?;
                if loaded
                    .error_text
                    .is_some_and(|why| why != "net::ERR_ABORTED")
                {
                    return Err(ApiError::new(
                        ErrorCode::NavigationFailed,
                        "the page did not load",
                    ));
                }
            }
            Op::Back { .. } | Op::Forward { .. } => {
                let history = cdp
                    .call(to, &GetNavigationHistory {})
                    .await
                    .map_err(cdp_error)?;
                let offset = if matches!(input, Op::Back { .. }) {
                    -1
                } else {
                    1
                };
                let entry = history
                    .current_index
                    .checked_add_signed(offset)
                    .and_then(|index| history.entries.get(index))
                    .ok_or_else(|| {
                        ApiError::new(ErrorCode::NotFound, "there is no page in that direction")
                    })?;
                self.desktop_session(tab, Some(document))?;
                self.check_human(people)?;
                cdp.call(to, &NavigateToHistoryEntry { entry_id: entry.id })
                    .await
                    .map_err(cdp_error)?;
            }
            Op::Reload { .. } => {
                cdp.call(to, &Reload::default()).await.map_err(cdp_error)?;
            }
            Op::New { .. } => return self.desktop_new(cdp, people).await.map(Some),
            Op::Focus { target, .. } => self.desktop_focus(cdp, target, people).await?,
            Op::Close { target, .. } => self.desktop_close(cdp, target).await?,
            Op::Text { text, .. } => {
                self.desktop_text(cdp, session, tab, document, people, &text)
                    .await?;
            }
            Op::Key { key, modifiers, .. } => desktop_key(cdp, session, &key, modifiers).await?,
            pointer => {
                let event = pointer.pointer_event()?;
                let (width, height) = self.desktop_viewport(tab).await?;
                if !(0.0..f64::from(width)).contains(&event.x)
                    || !(0.0..f64::from(height)).contains(&event.y)
                {
                    return Err(ApiError::invalid_argument(
                        "point outside the visible viewport",
                    ));
                }
                self.desktop_session(tab, Some(document))?;
                self.check_human(people)?;
                cdp.call(to, &event).await.map_err(cdp_error)?;
            }
        }
        Ok(None)
    }

    async fn desktop_new(&self, cdp: &Cdp, people: People) -> Result<TabId, ApiError> {
        if self.inner.lock().tabs.len() >= self.inner.options.tab_limit {
            return Err(ApiError::new(
                ErrorCode::TabLimit,
                "the workspace has reached its tab limit",
            ));
        }
        // The native shell supplies its own new-tab UI over a blank WebContents.
        // External Chromium has an internal new-tab document instead.
        let native = self.inner.options.native;
        let url = if native {
            address::BLANK
        } else {
            "chrome://newtab/"
        };
        let created = cdp
            .call(None, &CreateTarget { url })
            .await
            .map_err(cdp_error)?;
        let target = self
            .inner
            .until(
                Some(Instant::now() + TAB_WAIT),
                &Cancel::new(),
                |state| match state.tab_of_target(&created.target_id) {
                    // An attached and configured target can still hold its initial
                    // blank page. Wait for the internal document, not its subresources.
                    Some(id) if desktop_start_ready(&state.tabs[&id], native) => Check::Done(id),
                    _ => Check::Later,
                },
            )
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::Timeout, "the new tab did not become ready"))?;

        self.desktop_focus(cdp, target, people).await?;
        Ok(target)
    }

    async fn desktop_close(&self, cdp: &Cdp, target: TabId) -> Result<(), ApiError> {
        let id = self
            .inner
            .lock()
            .tabs
            .get(&target)
            .ok_or_else(|| tab_gone(target))?
            .target
            .clone();
        cdp.call(None, &CloseTarget { target_id: &id })
            .await
            .map_err(cdp_error)?;
        self.inner
            .until(Some(Instant::now() + TAB_WAIT), &Cancel::new(), |state| {
                if state.tabs.contains_key(&target) {
                    Check::Later
                } else {
                    Check::Done(())
                }
            })
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::Timeout, "the tab did not close"))?;

        Ok(())
    }

    async fn desktop_focus(
        &self,
        cdp: &Cdp,
        target: TabId,
        people: People,
    ) -> Result<(), ApiError> {
        let session = self
            .inner
            .lock()
            .tabs
            .get(&target)
            .ok_or_else(|| tab_gone(target))?
            .session
            .clone();
        self.check_human(people)?;
        cdp.call(Some(&session), &BringToFront {})
            .await
            .map_err(cdp_error)?;
        self.check_human(people)?;
        let mut state = self.inner.lock();
        if !state.tabs.contains_key(&target) {
            return Err(tab_gone(target));
        }
        state.active = Some(target);
        state.front = Some(target);
        drop(state);
        self.inner.changed.notify_waiters();
        Ok(())
    }
}

impl DesktopInput {
    fn pointer_event(self) -> Result<DispatchMouseEvent, ApiError> {
        match self {
            Self::Mouse {
                kind,
                x,
                y,
                buttons,
                count,
                ..
            } if buttons <= 1 && (1..=2).contains(&count) => {
                let (kind, button, click_count) = match kind {
                    DesktopMouseKind::Down => (MouseEventType::MousePressed, "left", count),
                    DesktopMouseKind::Up => (MouseEventType::MouseReleased, "left", count),
                    DesktopMouseKind::Move => (MouseEventType::MouseMoved, "none", 0),
                };
                Ok(DispatchMouseEvent {
                    kind,
                    x,
                    y,
                    button,
                    buttons,
                    click_count,
                })
            }
            Self::Scroll { x, y, dx, dy, .. } if dx.abs() <= 10_000.0 && dy.abs() <= 10_000.0 => {
                Ok(DispatchMouseEvent {
                    kind: MouseEventType::MouseWheel {
                        delta_x: dx,
                        delta_y: dy,
                    },
                    x,
                    y,
                    button: "none",
                    buttons: 0,
                    click_count: 0,
                })
            }
            _ => Err(ApiError::invalid_argument("invalid desktop pointer event")),
        }
    }
}

/// Headless Chromium needs the editor command that the native menu would have supplied.
/// The command is determined here, never accepted from the workspace.
#[derive(Serialize)]
struct DesktopKeyDown<'a> {
    #[serde(flatten)]
    event: DispatchKeyEvent<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commands: Option<[&'static str; 1]>,
}

async fn desktop_key(
    cdp: &Cdp,
    session: &SessionId,
    key: &str,
    modifiers: u8,
) -> Result<(), ApiError> {
    if key.len() > 32 || modifiers > 15 || (key.contains('+') && key != "+") {
        return Err(ApiError::invalid_argument("invalid key or modifier"));
    }
    let (implied, key) =
        keys::chord(key).map_err(|_| ApiError::invalid_argument("unknown desktop key"))?;
    let modifiers = modifiers | implied;
    let text = key
        .text
        .as_deref()
        .filter(|_| !key.prints || modifiers & (keys::ALT | keys::CONTROL | keys::META) == 0);
    let down = DispatchKeyEvent {
        kind: if text.is_some() {
            KeyEventType::KeyDown
        } else {
            KeyEventType::RawKeyDown
        },
        key: &key.key,
        code: &key.code,
        windows_virtual_key_code: key.vk,
        modifiers,
        text,
    };
    let up = DispatchKeyEvent {
        kind: KeyEventType::KeyUp,
        text: None,
        ..down
    };
    let down = DesktopKeyDown {
        event: down,
        commands: (matches!(modifiers, keys::CONTROL | keys::META)
            && key.key.eq_ignore_ascii_case("a"))
        .then_some(["selectAll"]),
    };
    // Put the release on the pipe immediately after the press, including when the page
    // opens a dialog during keydown or the workspace disconnects while awaiting the answer.
    let (pressed, released) = tokio::join!(
        biased;
        cdp.call_raw(Some(session), DispatchKeyEvent::METHOD, &down),
        cdp.call(Some(session), &up),
    );
    pressed.map_err(cdp_error)?;
    released.map_err(cdp_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Policy, Refused, StepSite, testkit::Recorded};
    use nb_api::{ToolName, tools::Receipt};
    use nb_cdp::fake::{Answer, FakeEvent};
    use serde_json::{Value, json};
    use std::sync::Arc;

    pub(super) struct Person;
    impl Policy for Person {
        fn control(&self) -> ControlState {
            ControlState::Human
        }
        fn admit(&self, _: ToolName) -> Result<(), ApiError> {
            Err(ApiError::new(ErrorCode::HumanInControl, "held"))
        }
        fn before_step(&self, _: &StepSite) -> Result<Option<Receipt>, Refused> {
            panic!("desktop input is not an agent step")
        }
    }
    pub(super) async fn workspace() -> Recorded {
        let recorded = Recorded::open_under(
            "form-post",
            Options {
                desktop: true,
                ..Options::default()
            },
            Arc::new(Person),
        )
        .await;
        recorded
            .driver
            .inner
            .ready_tab(None, &Cancel::new())
            .await
            .unwrap();
        recorded.browser.answer(
            "Page.getLayoutMetrics",
            Answer::Result(json!({
                "cssLayoutViewport":{"clientWidth":1280,"clientHeight":720,"pageX":0,"pageY":0},
                "cssVisualViewport":{"clientWidth":1200,"clientHeight":600,"pageX":0,"pageY":0}
            })),
        );
        recorded
    }
    pub(super) async fn send(recorded: &Recorded, input: Value) -> Result<(), ApiError> {
        let input: DesktopInput = serde_json::from_value(input).unwrap();
        let document = recorded
            .driver
            .desktop_document(input.tab())
            .unwrap_or_default();
        recorded
            .driver
            .desktop_input(input, document)
            .await
            .map(|_| ())
    }

    #[tokio::test(start_paused = true)]
    async fn a_queued_command_cannot_run_after_another_person_takes_the_same_tab() {
        use std::sync::atomic::{AtomicU32, Ordering};

        struct Turns(AtomicU32);
        impl Policy for Turns {
            fn control(&self) -> ControlState {
                ControlState::Human
            }
            fn people(&self) -> People {
                People {
                    takes: self.0.load(Ordering::Acquire),
                    pauses: 0,
                }
            }
            fn admit(&self, tool: ToolName) -> Result<(), ApiError> {
                Person.admit(tool)
            }
            fn before_step(&self, site: &StepSite) -> Result<Option<Receipt>, Refused> {
                Person.before_step(site)
            }
        }
        let policy = Arc::new(Turns(AtomicU32::new(1)));
        let r = Recorded::open_under(
            "form-post",
            Options {
                desktop: true,
                native: true,
                ..Options::default()
            },
            policy.clone(),
        )
        .await;
        let tab = TabId(1);
        let document = r.driver.desktop_document(tab).unwrap();
        let input = |turn| {
            r.driver
                .desktop_input_checked(DesktopInput::Reload { tab }, document, Some(turn))
        };
        let occupied = r.driver.inner.turn.lock().await;
        let queued = input(1);
        tokio::pin!(queued);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(5), &mut queued)
                .await
                .is_err()
        );
        policy.0.store(2, Ordering::Release);
        drop(occupied);
        assert_eq!(queued.await.unwrap_err().code, ErrorCode::WrongState);
        assert_eq!(input(1).await.unwrap_err().code, ErrorCode::WrongState);
        assert_eq!(r.sent("Page.reload"), 0);
        input(2).await.unwrap();
        assert_eq!(r.sent("Page.reload"), 1);
    }

    #[tokio::test]
    async fn resize_fits_the_active_tab_without_allowing_unbounded_surfaces() {
        let r = workspace().await;
        let method = "Emulation.setDeviceMetricsOverride";
        r.browser.answer(method, Answer::Result(json!({})));
        for (width, height) in [(0, 480), (720, 150), (2561, 800), (1250, 1601)] {
            let bad = json!({"op":"resize","tab":"t1","width":width,"height":height});
            assert_eq!(
                send(&r, bad).await.unwrap_err().code,
                ErrorCode::InvalidArgument
            );
        }
        assert_eq!(r.sent(method), 0);
        send(
            &r,
            json!({"op":"resize","tab":"t1","width":1040,"height":650}),
        )
        .await
        .unwrap();
        let command = r
            .browser
            .requests()
            .into_iter()
            .find(|msg| msg.method == method)
            .unwrap();
        assert_eq!(command.session_id.as_deref(), Some("page"));
        assert_eq!(
            command.params,
            json!({"width":1040,"height":650,"deviceScaleFactor":1.0,"mobile":false})
        );
    }

    #[test]
    fn input_accepts_only_known_fields_and_operations_on_a_named_tab() {
        for bad in [
            json!({"op":"new"}),
            json!({"op":"reload","tab":"t1","script":"anything"}),
            json!({"op":"navigate","tab":"t1"}),
            json!({"op":"Runtime.evaluate","tab":"t1"}),
            json!({"op":"key","tab":"t1","key":"a","modifiers":4,"commands":["selectAll"]}),
            json!({"op":"mouse","tab":"t1","kind":"right","x":10,"y":11,"buttons":1,"count":1}),
        ] {
            assert!(serde_json::from_value::<DesktopInput>(bad).is_err());
        }
    }

    #[tokio::test]
    async fn input_requires_control_and_the_tab_and_coordinates_on_screen() {
        let agent = Recorded::open_with(
            "form-post",
            Options {
                desktop: true,
                ..Options::default()
            },
        )
        .await;
        let text = json!({"op":"text","tab":"t1","text":"서울"});
        assert_eq!(
            send(&agent, text.clone()).await.unwrap_err().code,
            ErrorCode::WrongState
        );
        let r = workspace().await;
        assert_eq!(
            r.driver.desktop_viewport(TabId(1)).await.unwrap(),
            (1200, 600)
        );
        for (bad, code) in [
            (
                json!({"op":"text","tab":"t2","text":"서울"}),
                ErrorCode::WrongState,
            ),
            (
                json!({"op":"mouse","tab":"t1","kind":"down","x":10,"y":600,"buttons":1,"count":1}),
                ErrorCode::InvalidArgument,
            ),
            (
                json!({"op":"scroll","tab":"t1","x":-1,"y":1,"dx":1,"dy":20}),
                ErrorCode::InvalidArgument,
            ),
            (
                json!({"op":"key","tab":"t1","key":"Enter","modifiers":16}),
                ErrorCode::InvalidArgument,
            ),
            (
                json!({"op":"navigate","tab":"t1","url":"file:///bad"}),
                ErrorCode::BlockedUrl,
            ),
        ] {
            assert_eq!(send(&r, bad).await.unwrap_err().code, code);
        }
        assert!(
            r.browser
                .requests()
                .iter()
                .all(|request| !request.method.starts_with("Input."))
        );
        for valid in [
            text,
            json!({"op":"key","tab":"t1","key":"Enter","modifiers":0}),
            json!({"op":"mouse","tab":"t1","kind":"down","x":1.5,"y":599,"buttons":1,"count":1}),
            json!({"op":"scroll","tab":"t1","x":10,"y":20,"dx":0,"dy":100}),
            json!({"op":"scroll","tab":"t1","x":10,"y":20,"dx":-35,"dy":0}),
        ] {
            send(&r, valid).await.unwrap();
        }
        let inputs = r
            .browser
            .requests()
            .into_iter()
            .filter(|req| req.method.starts_with("Input."))
            .collect::<Vec<_>>();
        assert_eq!(inputs.len(), 9);
        assert!(
            inputs
                .iter()
                .all(|r| r.session_id.as_deref() == Some("page"))
        );
        assert_eq!(inputs[0].params["type"], "rawKeyDown");
        assert_eq!(inputs[1].method, "Input.imeSetComposition");
        assert_eq!(inputs[2].params["text"], "서울");
        assert_eq!(inputs[3].params["type"], "keyUp");
        assert_eq!(inputs[4].params["type"], "keyDown");
        assert_eq!(inputs[5].params["type"], "keyUp");
        assert_eq!(inputs[6].params["type"], "mousePressed");
        assert!(inputs[6].params.get("deltaX").is_none());
        assert!(inputs[6].params.get("deltaY").is_none());
        assert_eq!(inputs[7].params["type"], "mouseWheel");
        assert_eq!(inputs[7].params["deltaX"], 0.0);
        assert_eq!(inputs[7].params["deltaY"], 100.0);
        assert_eq!(inputs[8].params["type"], "mouseWheel");
        assert_eq!(inputs[8].params["deltaX"], -35.0);
        assert_eq!(inputs[8].params["deltaY"], 0.0);
    }

    #[tokio::test]
    async fn input_from_an_older_document_in_the_same_tab_is_not_sent() {
        let r = workspace().await;
        let tab = TabId(1);
        let document = r.driver.desktop_document(tab).unwrap();
        let input = DesktopInput::Text {
            tab,
            text: "stale".into(),
        };
        let rejected = r
            .driver
            .desktop_input(input, document + 1)
            .await
            .unwrap_err();
        assert_eq!(rejected.code, ErrorCode::WrongState);
        assert!(
            r.browser
                .requests()
                .iter()
                .all(|request| request.method != "Input.insertText")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_dialog_releases_input_and_only_its_current_answer_reaches_the_browser() {
        let r = workspace().await;
        let page = Some("page");
        let tab = TabId(1);
        let dialog = || {
            FakeEvent::new(
                page,
                "Page.javascriptDialogOpening",
                json!({"type":"prompt","message":"이름"}),
            )
        };
        r.browser
            .answer_after("Input.dispatchMouseEvent", vec![dialog()], Answer::Silent);
        let click = send(
            &r,
            json!({"op":"mouse","tab":"t1","kind":"up","x":5,"y":9,"buttons":0,"count":1}),
        );
        let (input, shown) = tokio::join!(click, r.driver.wait_desktop_dialog(tab));
        input.unwrap();
        let shown = shown.unwrap();
        assert_eq!(shown.message, "이름");
        assert_eq!(shown.kind, DialogKind::Prompt);
        assert!(r.driver.desktop_dialog(TabId(2)).is_none());
        assert_eq!(
            send(&r, json!({"op":"text","tab":"t1","text":"stale"}))
                .await
                .unwrap_err()
                .code,
            ErrorCode::DialogOpen
        );
        let reply = json!({"op":"dialog","tab":"t1","id":shown.id,"accept":true,"text":"서울"});
        let closed = || FakeEvent::new(page, "Page.javascriptDialogClosed", json!({"result":true}));
        r.browser.answer_after(
            "Page.handleJavaScriptDialog",
            vec![closed(), dialog()],
            Answer::Result(json!({})),
        );
        send(&r, reply.clone()).await.unwrap();
        let second = r.driver.wait_desktop_dialog(tab).await.unwrap();
        assert_ne!(second.id, shown.id);
        assert_eq!(
            send(&r, reply).await.unwrap_err().code,
            ErrorCode::WrongState
        );
        r.browser.answer_after(
            "Page.handleJavaScriptDialog",
            vec![closed()],
            Answer::Result(json!({})),
        );
        send(
            &r,
            json!({"op":"dialog","tab":"t1","id":second.id,"accept":false}),
        )
        .await
        .unwrap();
        assert!(r.driver.desktop_dialog(tab).is_none());
        let commands: Vec<_> = r
            .browser
            .requests()
            .into_iter()
            .filter(|request| request.method == "Page.handleJavaScriptDialog")
            .map(|request| request.params)
            .collect();
        assert_eq!(
            json!(commands),
            json!([{"accept":true,"promptText":"서울"},{"accept":false}])
        );
    }

    #[tokio::test]
    async fn only_the_select_all_shortcut_supplies_an_editor_command_on_key_down() {
        let r = workspace().await;
        for (key, modifiers) in [("a", 4), ("a", 2), ("a", 0), ("b", 4)] {
            send(
                &r,
                json!({"op":"key","tab":"t1","key":key,"modifiers":modifiers}),
            )
            .await
            .unwrap();
        }
        let commands = r
            .browser
            .requests()
            .into_iter()
            .filter(|req| req.method == "Input.dispatchKeyEvent")
            .map(|req| req.params["commands"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            json!(commands),
            json!([
                ["selectAll"],
                null,
                ["selectAll"],
                null,
                null,
                null,
                null,
                null
            ])
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_popup_reusing_its_initial_world_can_still_report_its_title() {
        let r = workspace().await;
        let opener = r.driver.inner.lock().tabs[&TabId(1)].target.clone();
        let session = Some("popup");
        r.browser.emit(None, "Target.attachedToTarget", json!({
            "sessionId":"popup", "waitingForDebugger":true,
            "targetInfo":{"targetId":"child","type":"page","url":"about:blank","title":"","openerId":opener}
        }));
        r.browser.emit(
            session,
            "Runtime.executionContextCreated",
            json!({
                "context":{"id":7,"name":crate::dispatch::WORLD,"auxData":{"frameId":"child"}}
            }),
        );
        // Chromium does not create a second isolated context when window.open
        // replaces the empty document with a same-origin destination.
        r.browser.emit(
            session,
            "Page.frameNavigated",
            json!({
                "frame":{"id":"child","loaderId":"next","url":"https://example.com/popup"}
            }),
        );
        for (id, title) in [(7, "popup title"), (8, "wrong world")] {
            r.browser.emit(session,"Runtime.bindingCalled",json!({
                "name":crate::model::BINDING,"executionContextId":id,"payload":format!("title:{title}")
            }));
        }
        r.browser
            .emit(session, "Runtime.executionContextsCleared", json!({}));
        r.browser.emit(
            session,
            "Runtime.bindingCalled",
            json!({
                "name":crate::model::BINDING,"executionContextId":7,"payload":"title:stale"
            }),
        );
        r.driver
            .inner
            .until(Some(Instant::now() + TAB_WAIT), &Cancel::new(), |state| {
                if state.tabs.get(&TabId(2)).is_some_and(|page| page.ready) {
                    Check::Done(())
                } else {
                    Check::Later
                }
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.driver.tabs()[1].title, "popup title");
    }

    #[tokio::test]
    async fn desktop_new_and_focus_change_the_agent_tab_and_refresh_its_title() {
        let r = workspace().await;
        let info = json!({"targetId":"other","type":"page","url":"chrome://newtab/","title":""});
        r.browser.answer_after("Target.createTarget",vec![
            FakeEvent::new(None,"Target.attachedToTarget",json!({"sessionId":"second","waitingForDebugger":true,"targetInfo":info})),
            FakeEvent::new(Some("second"),"Page.frameNavigated",json!({
                "frame":{"id":"other","loaderId":"new-tab","url":"chrome://new-tab-page/"}
            })),
            FakeEvent::new(Some("second"),"Runtime.executionContextCreated",json!({
                "context":{"id":11, "name":crate::dispatch::WORLD, "auxData":{"frameId":"other"}}
            })),
            FakeEvent::new(Some("second"),"Runtime.bindingCalled",json!({
                "name":crate::model::BINDING,"executionContextId":11,"payload":"title:새 탭"
            })),
            FakeEvent::new(Some("second"),"Runtime.bindingCalled",json!({
                "name":crate::model::BINDING,"executionContextId":12,"payload":"title:ignored"
            })),
        ],Answer::Result(json!({"targetId":"other"})));
        let doc = r.driver.desktop_document(TabId(1)).unwrap();
        let id = r
            .driver
            .desktop_input(DesktopInput::New { tab: TabId(1) }, doc)
            .await
            .unwrap();
        assert_eq!(id, Some(TabId(2)));
        let created = r
            .browser
            .requests()
            .into_iter()
            .find(|request| request.method == "Target.createTarget")
            .unwrap();
        assert_eq!(created.params["url"], "chrome://newtab/");
        let tabs = r.driver.tabs();
        assert!(tabs[1].active);
        assert!(tabs[1].is_new_tab_page());
        assert_eq!(tabs[1].title, "새 탭");
        assert_eq!(
            send(&r, json!({"op":"text","tab":"t1","text":"stale"}))
                .await
                .unwrap_err()
                .code,
            ErrorCode::WrongState
        );
        send(&r, json!({"op":"focus","tab":"t2","target":"t1"}))
            .await
            .unwrap();
        assert!(r.driver.tabs()[0].active);
        r.browser.answer_after(
            "Target.closeTarget",
            vec![FakeEvent::new(
                None,
                "Target.detachedFromTarget",
                json!({"sessionId":"second"}),
            )],
            Answer::Result(json!({})),
        );
        send(&r, json!({"op":"close","tab":"t1","target":"t2"}))
            .await
            .unwrap();
        assert_eq!(r.driver.tabs().len(), 1);
    }
}
