//! The `Page` domain.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::runtime::ExecutionContextId;
use super::{Empty, protocol};

#[derive(Debug, Default, Serialize)]
pub struct Enable {}
protocol!(command Enable = "Page.enable" => Empty);

/// Turns [`LifecycleEvent`] on.
#[derive(Debug, Serialize)]
pub struct SetLifecycleEventsEnabled {
    pub enabled: bool,
}
protocol!(command SetLifecycleEventsEnabled = "Page.setLifecycleEventsEnabled" => Empty);

/// Runs `source` in every new document of the session's frames before the page's own scripts.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddScriptToEvaluateOnNewDocument<'a> {
    pub source: &'a str,
    /// The isolated world to run in, apart from the page's scripts.
    pub world_name: &'a str,
    /// Also runs it now in the documents that are already there.
    pub run_immediately: bool,
}
protocol!(command AddScriptToEvaluateOnNewDocument<'_> = "Page.addScriptToEvaluateOnNewDocument" => Empty);

/// The id of the isolated world `world_name` in a frame's current document; the world is
/// created if it is not there.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateIsolatedWorld<'a> {
    pub frame_id: &'a str,
    pub world_name: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolatedWorld {
    pub execution_context_id: ExecutionContextId,
}
protocol!(command CreateIsolatedWorld<'_> = "Page.createIsolatedWorld" => IsolatedWorld);

/// The frames this session reaches: its root frame and the child frames in the same process.
#[derive(Debug, Default, Serialize)]
pub struct GetFrameTree {}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameTreeResult {
    pub frame_tree: FrameTree,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameTree {
    pub frame: OwnedFrame,
    #[serde(default)]
    pub child_frames: Vec<FrameTree>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedFrame {
    pub id: String,
    pub parent_id: Option<String>,
    pub loader_id: String,
    pub url: String,
}
protocol!(command GetFrameTree = "Page.getFrameTree" => FrameTreeResult);

#[derive(Debug, Serialize)]
pub struct Navigate<'a> {
    pub url: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigated {
    /// Absent for a navigation within the document.
    pub loader_id: Option<String>,
    /// Set when the navigation failed, for example `net::ERR_EMPTY_RESPONSE`.
    pub error_text: Option<String>,
}
protocol!(command Navigate<'_> = "Page.navigate" => Navigated);

#[derive(Debug, Default, Serialize)]
pub struct Reload {
    #[serde(rename = "ignoreCache", skip_serializing_if = "std::ops::Not::not")]
    pub ignore_cache: bool,
    /// Refuse to resend a different document if another navigation won the race.
    #[serde(rename = "loaderId", skip_serializing_if = "Option::is_none")]
    pub loader_id: Option<Box<str>>,
}
protocol!(command Reload = "Page.reload" => Empty);

/// Gives up the navigation under way. The browser itself answers, also while it holds the
/// commands to a page that waits for a navigation's response.
#[derive(Debug, Default, Serialize)]
pub struct StopLoading {}
protocol!(command StopLoading = "Page.stopLoading" => Empty);

#[derive(Debug, Default, Serialize)]
pub struct GetNavigationHistory {}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationHistory {
    pub current_index: usize,
    pub entries: Vec<NavigationEntry>,
}

#[derive(Debug, Deserialize)]
pub struct NavigationEntry {
    pub id: i64,
}
protocol!(command GetNavigationHistory = "Page.getNavigationHistory" => NavigationHistory);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigateToHistoryEntry {
    pub entry_id: i64,
}
protocol!(command NavigateToHistoryEntry = "Page.navigateToHistoryEntry" => Empty);

/// Where the session's root frame is scrolled to and how large its viewport is.
#[derive(Debug, Default, Serialize)]
pub struct GetLayoutMetrics {}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutMetrics {
    pub css_layout_viewport: LayoutViewport,
    /// The visible area of the page in CSS pixels. Older recordings omit it.
    pub css_visual_viewport: Option<LayoutViewport>,
}

/// In CSS pixels.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutViewport {
    /// How far the document is scrolled.
    pub page_x: f64,
    pub page_y: f64,
    pub client_width: f64,
    pub client_height: f64,
}
protocol!(command GetLayoutMetrics = "Page.getLayoutMetrics" => LayoutMetrics);

/// A picture of what the tab shows, as it is drawn now: no clip and no scale, which would go
/// through device emulation and repaint the page.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureScreenshot {
    /// `jpeg`, `png` or `webp`.
    pub format: &'static str,
    /// 0 to 100, for `jpeg`.
    pub quality: u8,
    /// Encodes faster and a little larger.
    pub optimize_for_speed: bool,
}

#[derive(Debug, Deserialize)]
pub struct Screenshot {
    /// The picture in base64.
    pub data: String,
}
protocol!(command CaptureScreenshot = "Page.captureScreenshot" => Screenshot);

/// Sends a [`ScreencastFrame`] whenever the tab is drawn anew, as long as the last ones are
/// acknowledged. A tab that is not the visible one of its window is not drawn.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartScreencast {
    /// `jpeg` or `png`.
    pub format: &'static str,
    /// 0 to 100, for `jpeg`.
    pub quality: u8,
    /// How many frames may wait for their acknowledgement; 3 in a browser that does not know
    /// this yet (Chromium before 154).
    pub max_frames_in_flight: u8,
    /// An acknowledgement brings the last frame that was held back, not only the next one.
    pub send_last_frame: bool,
}
protocol!(command StartScreencast = "Page.startScreencast" => Empty);

#[derive(Debug, Serialize)]
pub struct StopScreencast {}
protocol!(command StopScreencast = "Page.stopScreencast" => Empty);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreencastFrameAck {
    /// [`ScreencastFrame::session_id`], which is no CDP session.
    pub session_id: i64,
}
protocol!(command ScreencastFrameAck = "Page.screencastFrameAck" => Empty);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreencastFrame<'a> {
    /// The picture in base64.
    #[serde(borrow)]
    pub data: Cow<'a, str>,
    pub metadata: ScreencastMetadata,
    pub session_id: i64,
}
protocol!(event ScreencastFrame<'a> = "Page.screencastFrame");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreencastMetadata {
    /// The size of what is drawn, in CSS pixels.
    pub device_width: f64,
    pub device_height: f64,
}

/// Makes the tab the visible one of its window.
#[derive(Debug, Default, Serialize)]
pub struct BringToFront {}
protocol!(command BringToFront = "Page.bringToFront" => Empty);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandleJavaScriptDialog<'a> {
    pub accept: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<&'a str>,
}
protocol!(command HandleJavaScriptDialog<'_> = "Page.handleJavaScriptDialog" => Empty);

/// With `enabled`, a file chooser does not open; [`FileChooserOpened`] arrives instead.
#[derive(Debug, Serialize)]
pub struct SetInterceptFileChooserDialog {
    pub enabled: bool,
}
protocol!(command SetInterceptFileChooserDialog = "Page.setInterceptFileChooserDialog" => Empty);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameAttached<'a> {
    pub frame_id: &'a str,
    pub parent_frame_id: &'a str,
}
protocol!(event FrameAttached<'a> = "Page.frameAttached");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameDetached<'a> {
    pub frame_id: &'a str,
    /// `remove`, or `swap` when the frame moves to another process and lives on.
    pub reason: Option<&'a str>,
}
protocol!(event FrameDetached<'a> = "Page.frameDetached");

/// A frame committed a new document.
#[derive(Debug, Deserialize)]
pub struct FrameNavigated<'a> {
    #[serde(borrow)]
    pub frame: Frame<'a>,
    /// `Navigation`, or `BackForwardCacheRestore` for a document that was kept and is shown
    /// again as it was.
    #[serde(rename = "type")]
    pub kind: Option<&'a str>,
}
protocol!(event FrameNavigated<'a> = "Page.frameNavigated");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame<'a> {
    pub id: &'a str,
    pub parent_id: Option<&'a str>,
    pub loader_id: &'a str,
    #[serde(borrow)]
    pub url: Cow<'a, str>,
    #[serde(borrow)]
    pub url_fragment: Option<Cow<'a, str>>,
    /// The address that failed, when this document is the browser's error page.
    #[serde(borrow)]
    pub unreachable_url: Option<Cow<'a, str>>,
}

/// A frame changed its address without loading a document: a fragment or the History API.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigatedWithinDocument<'a> {
    pub frame_id: &'a str,
    #[serde(borrow)]
    pub url: Cow<'a, str>,
}
protocol!(event NavigatedWithinDocument<'a> = "Page.navigatedWithinDocument");

/// The page asked for a navigation, for example through a link or a form. It may still be
/// cancelled.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameRequestedNavigation<'a> {
    pub frame_id: &'a str,
    #[serde(borrow)]
    pub url: Cow<'a, str>,
    /// `currentTab`, `newTab`, `newWindow` or `download`.
    pub disposition: &'a str,
}
protocol!(event FrameRequestedNavigation<'a> = "Page.frameRequestedNavigation");

/// The browser started a navigation of a frame, whoever asked for it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameStartedNavigating<'a> {
    pub frame_id: &'a str,
    #[serde(borrow)]
    pub url: Cow<'a, str>,
    pub loader_id: &'a str,
    /// `sameDocument` and `historySameDocument` load no document.
    pub navigation_type: &'a str,
}
protocol!(event FrameStartedNavigating<'a> = "Page.frameStartedNavigating");

/// A frame has nothing left to load, also after a navigation that was given up.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameStoppedLoading<'a> {
    pub frame_id: &'a str,
}
protocol!(event FrameStoppedLoading<'a> = "Page.frameStoppedLoading");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleEvent<'a> {
    pub frame_id: &'a str,
    pub loader_id: &'a str,
    /// `init`, `commit`, `DOMContentLoaded`, `load` and others.
    pub name: &'a str,
}
protocol!(event LifecycleEvent<'a> = "Page.lifecycleEvent");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavascriptDialogOpening<'a> {
    #[serde(borrow)]
    pub message: Cow<'a, str>,
    /// `alert`, `confirm`, `prompt` or `beforeunload`.
    #[serde(rename = "type")]
    pub kind: &'a str,
}
protocol!(event JavascriptDialogOpening<'a> = "Page.javascriptDialogOpening");

#[derive(Debug, Deserialize)]
pub struct JavascriptDialogClosed {
    /// Whether it was accepted.
    pub result: bool,
}
protocol!(event JavascriptDialogClosed = "Page.javascriptDialogClosed");

/// The page opened a file chooser, which the browser held back.
#[derive(Debug, Deserialize)]
pub struct FileChooserOpened {}
protocol!(event FileChooserOpened = "Page.fileChooserOpened");
