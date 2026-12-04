//! The `Target` domain.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{Empty, SessionId, protocol};

/// Attaches the session it is sent on to its related targets, those open now and those to come.
/// On the browser session that is every tab; on a tab's session, its out-of-process frames.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAutoAttach {
    pub auto_attach: bool,
    /// New targets stay paused until `Runtime.runIfWaitingForDebugger` on their session.
    pub wait_for_debugger_on_start: bool,
    /// Flat sessions: commands for a target carry its `sessionId` instead of being wrapped.
    pub flatten: bool,
}
protocol!(command SetAutoAttach = "Target.setAutoAttach" => Empty);

/// A session with a target was opened. It arrives on the session that auto-attached.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedToTarget<'a> {
    pub session_id: &'a str,
    #[serde(borrow)]
    pub target_info: TargetInfo<'a>,
    pub waiting_for_debugger: bool,
}
protocol!(event AttachedToTarget<'a> = "Target.attachedToTarget");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetInfo<'a> {
    /// For a frame target this is also the id of its root frame.
    pub target_id: &'a str,
    /// `page`, `iframe`, `worker`, `browser_ui` and others.
    #[serde(rename = "type")]
    pub kind: &'a str,
    #[serde(borrow)]
    pub title: Cow<'a, str>,
    #[serde(borrow)]
    pub url: Cow<'a, str>,
    /// The target that opened this one, for a popup or a `target=_blank` tab with an opener.
    pub opener_id: Option<&'a str>,
    /// For an out-of-process frame: the frame it sits in.
    pub parent_frame_id: Option<&'a str>,
    /// Set for a page that is not a tab, such as `prerender`.
    pub subtype: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachedFromTarget<'a> {
    pub session_id: &'a str,
}
protocol!(event DetachedFromTarget<'a> = "Target.detachedFromTarget");

/// What the browser knows of a target now. A session that only auto-attaches is not told
/// when a title changes (`Target.targetInfoChanged` needs target discovery), so it asks.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetTargetInfo<'a> {
    pub target_id: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GotTargetInfo {
    pub target_info: TargetState,
}

#[derive(Debug, Deserialize)]
pub struct TargetState {
    pub title: String,
}
protocol!(command GetTargetInfo<'_> = "Target.getTargetInfo" => GotTargetInfo);

/// Opens a tab.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTarget<'a> {
    pub url: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedTarget {
    pub target_id: String,
}
protocol!(command CreateTarget<'_> = "Target.createTarget" => CreatedTarget);

/// Closes a tab without running its `beforeunload` handlers.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseTarget<'a> {
    pub target_id: &'a str,
}
protocol!(command CloseTarget<'_> = "Target.closeTarget" => Empty);

/// A session id as an owned value, from the text an event carries.
impl From<&str> for SessionId {
    fn from(id: &str) -> Self {
        SessionId::new(id)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::CdpOptions;
    use crate::fake::FakeBrowser;

    #[tokio::test]
    async fn parses_attached_to_target_and_skips_other_events() {
        let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
        let mut events = cdp.subscribe(None);
        browser.emit(None, "Target.targetCreated", json!({"targetInfo": {}}));
        browser.emit(
            None,
            "Target.attachedToTarget",
            json!({
                "sessionId": "S1",
                "targetInfo": {
                    "targetId": "T1", "type": "page", "url": "https://example.com/",
                    "title": "Example \"quoted\"", "attached": true, "canAccessOpener": false,
                    "openerId": "T0",
                },
                "waitingForDebugger": true,
            }),
        );
        let other = events.next().await.unwrap();
        assert!(other.parse::<AttachedToTarget<'_>>().is_none());
        let attached = events.next().await.unwrap();
        let attached = attached.parse::<AttachedToTarget<'_>>().unwrap().unwrap();
        assert_eq!(attached.session_id, "S1");
        assert_eq!(attached.target_info.kind, "page");
        assert_eq!(attached.target_info.url, "https://example.com/");
        assert_eq!(attached.target_info.title, "Example \"quoted\"");
        assert_eq!(attached.target_info.opener_id, Some("T0"));
        assert!(attached.waiting_for_debugger);
    }
}
