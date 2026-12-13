//! A single snapshot of the native shell's render targets, never part of agent state.

use nb_api::{PageText, TabId};
use serde::Serialize;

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
    pub tabs: Vec<NativeTab>,
    pub dialog: Option<DesktopDialog>,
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
        Some(NativeDesktop { tabs, dialog })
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
