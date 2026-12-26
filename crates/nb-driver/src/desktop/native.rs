//! A single snapshot of the native shell's render targets, never part of agent state.

use std::time::Duration;

use nb_api::control::ControlState;
use nb_api::site::Binding;
use nb_api::tools::{CookieOp, DiagnosticOp, ExtractWhat, Step, TabOp};
use nb_api::{PageText, TabId, ToolName};
use serde::Serialize;
use tokio::time::Instant;

use super::{DesktopDialog, DesktopInput};
use crate::Driver;

#[derive(Serialize)]
pub struct NativeTab {
    pub id: TabId,
    pub target: Box<str>,
    pub document: u64,
    pub title: String,
    pub active: bool,
    pub url: String,
}

#[derive(Serialize)]
pub struct NativeDesktop {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<&'static str>,
    pub tabs: Vec<NativeTab>,
    pub dialog: Option<DesktopDialog>,
}

/// Only the operation kind may cross into the desktop overlay. No arguments or identifiers.
pub(crate) struct Activity {
    kind: &'static str,
    until: Option<Instant>,
}

impl Activity {
    fn new(kind: &'static str) -> Self {
        Self { kind, until: None }
    }

    pub(crate) fn for_tool(tool: ToolName) -> Option<Self> {
        Some(Self::new(match tool {
            ToolName::Snapshot => "snapshot",
            ToolName::Find => "find",
            ToolName::Extract => "extract",
            ToolName::RequestHelp => "request_help",
            ToolName::Act | ToolName::Plugin(_) => return None,
        }))
    }
}

impl crate::model::State {
    pub(crate) fn begin_plugin(&mut self, binding: Option<Binding>) {
        let Some((tool @ ToolName::Plugin(_), cancel)) = &self.call else {
            return;
        };
        if cancel.is_cancelled() {
            return;
        }
        // A package can choose its own tool names. Only a validated search
        // binding distinguishes search and detail, never a workflow's name.
        let kind = match binding {
            Some(Binding::Places) if tool.detail() => "places.detail",
            Some(Binding::Places) => "places.search",
            Some(Binding::Products) if tool.detail() => "products.detail",
            Some(Binding::Products) => "products.search",
            None => "plugin.run",
        };
        self.native_activity = Some(Activity::new(kind));
    }

    /// The native shell only receives fixed labels. No URL, preference
    /// name, search argument or diagnostic result goes through this path.
    pub(crate) fn begin_diagnostic_read(&mut self, what: ExtractWhat) {
        let Some((ToolName::Extract, cancel)) = &self.call else {
            return;
        };
        if cancel.is_cancelled() {
            return;
        }
        let kind = match what {
            ExtractWhat::Cookies => "extract.cookies",
            ExtractWhat::Requests => "extract.requests",
            ExtractWhat::Console => "extract.console",
            ExtractWhat::Performance => "extract.performance",
            _ => return,
        };
        self.native_activity = Some(Activity::new(kind));
    }

    pub(crate) fn begin_step(&mut self, step: &Step) {
        let Some((ToolName::Act, cancel)) = &self.call else {
            return;
        };
        if cancel.is_cancelled() {
            return;
        }
        let kind = match step {
            Step::Goto { .. } => "act.goto",
            Step::Pointer { to: Some(_), .. } => "act.drag",
            Step::Click { .. } | Step::Pointer { to: None, .. } => "act.click",
            Step::Type { .. } => "act.type",
            Step::Fill { .. } => "act.fill",
            Step::Press { .. } => "act.press",
            Step::Hover { .. } => "act.hover",
            Step::Select { .. } => "act.select",
            Step::Check { .. } => "act.check",
            Step::Upload { .. } => "act.upload",
            Step::Scroll { .. } => "act.scroll",
            Step::Back {} => "act.back",
            Step::Forward {} => "act.forward",
            Step::Reload {} => "act.reload",
            Step::Cookie(edit) => match edit.op {
                CookieOp::Set => "act.cookie.set",
                CookieOp::Delete => "act.cookie.delete",
            },
            Step::Diagnostics { op, .. } => match op {
                DiagnosticOp::Start => "act.diagnostics.start",
                DiagnosticOp::StartVerbose => "act.diagnostics.start_verbose",
                DiagnosticOp::Clear => "act.diagnostics.clear",
                DiagnosticOp::Stop => "act.diagnostics.stop",
                DiagnosticOp::ReloadNoCache => "act.diagnostics.reload_no_cache",
                DiagnosticOp::ReloadSlow => "act.diagnostics.reload_slow",
            },
            Step::Wait { .. } => "act.wait",
            Step::Tab { op, .. } => match op {
                TabOp::New => "act.tab.new",
                TabOp::Focus => "act.tab.focus",
                TabOp::Close => "act.tab.close",
            },
            Step::Dialog { .. } => "act.dialog",
        };
        self.native_activity = Some(Activity::new(kind));
    }

    pub(crate) fn finish_activity(&mut self) {
        if self
            .call
            .as_ref()
            .is_none_or(|(_, cancel)| cancel.is_cancelled())
        {
            self.native_activity = None;
        } else if let Some(activity) = &mut self.native_activity {
            // Let the existing desktop poll see a short call. Never delay a turn for the UI.
            activity.until = Some(Instant::now() + Duration::from_secs(1));
        }
    }

    fn current_activity(&self) -> Option<&'static str> {
        let activity = self.native_activity.as_ref()?;
        if activity.until.is_some_and(|end| Instant::now() >= end)
            || self
                .call
                .as_ref()
                .is_some_and(|(_, cancel)| cancel.is_cancelled())
        {
            return None;
        }
        Some(activity.kind)
    }
}

impl Driver {
    /// Capture target, document, active tab and dialog under the same model lock.
    /// A target that is still attaching must not receive any native input.
    #[must_use]
    pub fn native_desktop(&self) -> Option<NativeDesktop> {
        if !(self.inner.options.native && self.inner.options.desktop) {
            return None;
        }
        let state = self.inner.lock();
        let mut dialog = None;
        let tabs = state
            .tabs
            .values()
            .filter_map(|tab| {
                let frame = tab.main_frame()?;
                if !tab.ready || frame.loader.is_empty() {
                    return None;
                }
                let active = state.active == Some(tab.id);
                if active {
                    dialog = tab.dialog.as_ref().map(DesktopDialog::from);
                }
                Some(NativeTab {
                    id: tab.id,
                    target: tab.target.clone(),
                    document: frame.doc,
                    title: PageText(&tab.title).to_string(),
                    active,
                    url: frame.url.clone(),
                })
            })
            .collect();
        let activity = if self.inner.policy.control() == ControlState::Agent {
            state.current_activity()
        } else {
            None
        };
        Some(NativeDesktop {
            activity,
            tabs,
            dialog,
        })
    }
}

impl DesktopInput {
    pub(super) fn native_command(&self) -> bool {
        matches!(
            self,
            Self::Navigate { .. }
                | Self::Back { .. }
                | Self::Forward { .. }
                | Self::Reload { .. }
                | Self::New { .. }
                | Self::Focus { .. }
                | Self::Close { .. }
                | Self::Dialog { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::tests::Person;
    use crate::testkit::{Recorded, settle};
    use crate::{AgentOnly, Cancel, Options, Policy};
    use serde_json::json;
    use std::sync::Arc;

    async fn workspace(person: bool) -> Recorded {
        let policy: Arc<dyn Policy> = if person {
            Arc::new(Person)
        } else {
            Arc::new(AgentOnly)
        };
        Recorded::open_under(
            "form-post",
            Options {
                desktop: true,
                native: true,
                ..Options::default()
            },
            policy,
        )
        .await
    }

    async fn popup(r: &Recorded, session: &str, opener: &str) {
        r.browser.emit(None, "Target.attachedToTarget",json!({
            "sessionId":session,"waitingForDebugger":true,
            "targetInfo":{"targetId":session,"type":"page","url":"about:blank","title":"","openerId":opener}
        }));
        let session_id = Some(session);
        r.browser.emit(
            session_id,
            "Page.frameNavigated",
            json!({
                "frame":{"id":session,"loaderId":"fresh","url":"https://example.org/popup"}
            }),
        );
        r.browser.emit(
            session_id,
            "Runtime.executionContextCreated",
            json!({
                "context":{"id":7,"name":crate::dispatch::WORLD,"auxData":{"frameId":session}}
            }),
        );
        r.browser.emit(
            session_id,
            "Runtime.bindingCalled",
            json!({
                "name":crate::model::BINDING,"executionContextId":7,"payload":"title:New title"
            }),
        );
        settle().await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_native_turns_show_the_latest_action_without_its_arguments() {
        use nb_api::ToolName;
        let r = workspace(false).await;
        let inner = &r.driver.inner;
        let activity = || r.driver.native_desktop().unwrap().activity;
        let cancel = Cancel::new();
        let turn = inner.enter(ToolName::Find, &cancel).await.unwrap();
        assert_eq!(activity(), Some("find"));
        drop(turn);
        assert_eq!(activity(), Some("find"));
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        assert_eq!(activity(), None);

        let turn = inner.enter(ToolName::Extract, &cancel).await.unwrap();
        inner
            .lock()
            .begin_diagnostic_read(nb_api::tools::ExtractWhat::Cookies);
        assert_eq!(activity(), Some("extract.cookies"));
        drop(turn);

        let turn = inner.enter(ToolName::Act, &cancel).await.unwrap();
        assert_eq!(activity(), None, "preflight is not an executed action");
        inner.lock().begin_step(&nb_api::tools::Step::Type {
            text: "never-display-this".to_owned(),
        });
        assert_eq!(activity(), Some("act.type"));
        let snapshot = serde_json::to_string(&r.driver.native_desktop()).unwrap();
        assert!(!snapshot.contains("never-display-this"));
        let cookie: nb_api::tools::Step = serde_json::from_value(json!({
            "do": "cookie", "op": "set", "origin": "https://hidden.example",
            "name": "private-name", "value": "private-value"
        }))
        .unwrap();
        inner.lock().begin_step(&cookie);
        assert_eq!(activity(), Some("act.cookie.set"));
        let snapshot = serde_json::to_string(&r.driver.native_desktop()).unwrap();
        for forbidden in ["hidden.example", "private-name", "private-value"] {
            assert!(!snapshot.contains(forbidden));
        }
        inner.lock().begin_step(&nb_api::tools::Step::Back {});
        assert_eq!(activity(), Some("act.back"));
        assert!(cancel.cancel());
        assert_eq!(activity(), None);
        drop(turn);
        assert_eq!(activity(), None);

        let server = Recorded::open("form-post").await;
        let _turn = server
            .driver
            .inner
            .enter(ToolName::Snapshot, &Cancel::new())
            .await
            .unwrap();
        assert!(server.driver.inner.lock().native_activity.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn plugin_activity_only_reports_a_fixed_kind_after_authorization() {
        use nb_api::site::Binding;
        let r = workspace(false).await;
        let inner = &r.driver.inner;
        for (name, binding, expected) in [
            ("private_payroll_detail", None, "plugin.run"),
            ("custom_search", Some(Binding::Places), "places.search"),
            ("custom_detail", Some(Binding::Places), "places.detail"),
            ("catalog_search", Some(Binding::Products), "products.search"),
            ("catalog_detail", Some(Binding::Products), "products.detail"),
        ] {
            let cancel = Cancel::new();
            let turn = inner.enter(name.parse().unwrap(), &cancel).await.unwrap();
            assert!(r.driver.native_desktop().unwrap().activity.is_none());
            inner.lock().begin_plugin(binding);
            inner.lock().begin_step(&nb_api::tools::Step::Back {});
            let native = r.driver.native_desktop().unwrap();
            assert_eq!(native.activity, Some(expected));
            assert!(!serde_json::to_string(&native).unwrap().contains(name));
            assert!(cancel.cancel());
            assert!(r.driver.native_desktop().unwrap().activity.is_none());
            drop(turn);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_capture_started_before_a_popup_reply_cannot_restore_the_old_title() {
        use crate::snapshot::Captured;
        use nb_api::TabId;
        use nb_api::tools::SnapshotMode;
        use tokio::time::{Duration, Instant};

        for keep in [false, true] {
            let r = workspace(false).await;
            let tab = TabId(1);
            let inner = &r.driver.inner;
            let earlier = inner
                .capture(tab, &Cancel::new(), Instant::now() + Duration::from_secs(3))
                .await
                .unwrap();
            r.browser.emit(
                Some("page"),
                "Runtime.executionContextCreated",
                json!({
                    "context":{"id":7,"name":crate::dispatch::WORLD,"auxData":{"frameId":r.frame()}}
                }),
            );
            r.browser.emit(Some("page"), "Runtime.bindingCalled", json!({
                "name":crate::model::BINDING,"executionContextId":7,"payload":"title:Child replied"
            }));
            settle().await;
            assert_eq!(r.driver.tabs()[0].title, "Child replied");
            if keep {
                let Captured::Page(capture) = earlier else {
                    panic!("expected a page")
                };
                inner.keep_capture(tab, *capture);
            } else {
                let observation = inner
                    .observe_captured(tab, SnapshotMode::Viewport, None, 2000, earlier)
                    .unwrap();
                assert_eq!(observation.data.page.title, "Child replied");
            }
            assert_eq!(r.driver.tabs()[0].title, "Child replied");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_external_chromium_reports_window_focus_and_installs_the_picker() {
        for (desktop, native) in [(true, true), (true, false), (false, false)] {
            let r = Recorded::open_with(
                "form-post",
                Options {
                    desktop,
                    native,
                    ..Options::default()
                },
            )
            .await;
            settle().await;
            let sent = r.browser.requests();
            let script = sent
                .iter()
                .find(|r| r.method == "Page.addScriptToEvaluateOnNewDocument")
                .unwrap()
                .params["source"]
                .as_str()
                .unwrap();
            assert_eq!(script.contains("watchTitle"), desktop);
            assert_eq!(script.contains("installPicker"), desktop && !native);
            assert_eq!(script.contains("'focused' : 'visible'"), desktop && !native);
            assert_eq!(r.sent("Browser.getWindowForTarget") > 0, desktop && !native);
            assert_eq!(r.driver.native_desktop().is_some(), native);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_active_human_tab_can_bring_its_popup_to_the_front() {
        let r = workspace(true).await;
        popup(&r, "first", r.frame()).await;
        popup(&r, "background", r.frame()).await;
        let view = r.driver.native_desktop().unwrap();
        assert_eq!(view.tabs.len(), 3);
        assert_eq!(view.tabs.iter().filter(|tab| tab.active).count(), 1);
        assert_eq!(view.tabs[1].target.as_ref(), "first");
        assert!(view.tabs[1].active);
        assert_eq!(view.tabs[1].title, "New title");
        assert!(
            r.driver
                .inner
                .lock()
                .tabs
                .values()
                .all(|tab| tab.person_typed)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_native_view_follows_an_explicit_act_not_a_background_popup() {
        let r = workspace(false).await;
        popup(&r, "child", r.frame()).await;
        assert!(r.driver.native_desktop().unwrap().tabs[0].active);
        // The native bridge can read the selection as soon as it sees this
        // command, before its reply ever reaches the driver.
        let observing = r.driver.clone();
        r.browser.respond("Page.bringToFront", move |request| {
            assert_eq!(request.session_id.as_deref(), Some("child"));
            assert!(observing.native_desktop().unwrap().tabs[1].active);
            (Vec::new(), nb_cdp::fake::Answer::Result(json!({})))
        });
        let result = r
            .act(
                json!({
                    "tab":"t2","steps":[{"do":"wait","ms":1}],"observe":"none"
                }),
                &Cancel::new(),
            )
            .await;
        assert!(result.ok, "{}", result.text);
        let view = r.driver.native_desktop().unwrap();
        assert!(view.tabs[1].active);
        assert!(!view.tabs[0].active);
        assert_eq!(view.tabs[1].target.as_ref(), "child");
        assert_eq!(r.sent("Page.bringToFront"), 1);
    }
}
