//! What the driver knows about the browser, kept current by CDP events alone: tabs, their
//! frames and documents, requests in flight, open dialogs. Checking any of it costs no round
//! trip to the browser.
//!
//! Memory per tab is bounded: frames by the page, requests by [`MAX_REQUESTS`], the navigation
//! log by [`MAX_NAV_EVENTS`], one capture (see [`crate::tree::MAX_NODES`]).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use nb_api::TabId;
use nb_api::tools::{DialogKind, OpenDialog, PageEvent};
use nb_cdp::protocol::browser::DownloadWillBegin;
use nb_cdp::protocol::dom::BackendNodeId;
use nb_cdp::protocol::input::{DispatchKeyEvent, DispatchMouseEvent, KeyEventType, MouseEventType};
use nb_cdp::protocol::network::{
    LoadingFailed, LoadingFinished, RequestWillBeSent, ResponseReceived,
};
use nb_cdp::protocol::page::{
    FileChooserOpened, FrameAttached, FrameDetached, FrameNavigated, FrameRequestedNavigation,
    FrameStartedNavigating, FrameStoppedLoading, FrameTree, JavascriptDialogClosed,
    JavascriptDialogOpening, LifecycleEvent, NavigatedWithinDocument,
};
use nb_cdp::protocol::runtime::{
    BindingCalled, ExecutionContextCreated, ExecutionContextDestroyed, ExecutionContextId,
};
use nb_cdp::protocol::target::{AttachedToTarget, DetachedFromTarget};
use nb_cdp::{Cdp, Event, SessionId};
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::address;
use crate::capture::Capture;
use crate::refs::RefTable;
use crate::snapshot::CutStore;
use crate::tree::{Answered, CHALLENGE_HEADER};
use crate::wait::Cancel;

mod response;
use response::ResponseRead;

/// Requests in flight remembered per tab. Past it new ones are not tracked, which can only end
/// a wait for quiet early.
pub(crate) const MAX_REQUESTS: usize = 512;

/// Page events (popups, dialogs, downloads) kept for the next `act` result.
pub(crate) const MAX_NOTES: usize = 32;
/// A request older than this is taken for a stream or a long poll and does not count as
/// activity.
pub(crate) const STREAM_AFTER: Duration = Duration::from_secs(5);
/// Marks of round trips remembered; a call waits for the few it has just sent.
const MAX_MARKS: usize = 64;
/// The most releases a tab keeps for when its dialog closes. One press opens a dialog and
/// nothing more is pressed while it is open, so one is what there ever is.
const MAX_UNRELEASED: usize = 4;

/// The second half of a press that opened a dialog. Chromium drops input that is sent to a
/// page while one of its dialogs is open, so the release is kept and sent when the dialog
/// has closed: the page never keeps a button or a key held down.
///
/// With a real mouse the dialog takes the release, and the page sees no `click`, whichever
/// way the dialog is answered. So the kept release of the mouse must not end in one: it is
/// sent where the button was pressed, as a release of the right button. The page gets a
/// `mouseup` (which ends what its `mousedown` began, such as a drag) and an `auxclick`, and
/// neither `click` nor `contextmenu`; no button is held afterwards and the next click works
/// (seen on Chromium 156 for both answers). A release of the left button there is a
/// `click`; one elsewhere gives the common ancestor the `click`; the middle button's
/// `auxclick` opens a link in a new tab; a release of the `back` button goes back in the
/// history.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Unreleased {
    /// The mouse button a step pressed, at a point of the tab's viewport.
    Mouse { x: f64, y: f64 },
    Key {
        modifiers: u8,
        key: Box<str>,
        code: Box<str>,
        vk: u32,
    },
}

impl Unreleased {
    /// Sends the release without waiting for its answer.
    pub fn send(&self, cdp: &Cdp, session: &SessionId) {
        let sent = match self {
            Self::Mouse { x, y } => cdp.send(
                Some(session),
                &DispatchMouseEvent {
                    kind: MouseEventType::MouseReleased,
                    x: *x,
                    y: *y,
                    button: "right",
                    buttons: 0,
                    click_count: 1,
                },
            ),
            Self::Key {
                modifiers,
                key,
                code,
                vk,
            } => cdp.send(
                Some(session),
                &DispatchKeyEvent {
                    kind: KeyEventType::KeyUp,
                    modifiers: *modifiers,
                    key,
                    code,
                    windows_virtual_key_code: *vk,
                    text: None,
                },
            ),
        };
        if let Err(error) = sent {
            tracing::debug!(%error, "the release after a dialog closed");
        }
    }
}
/// The servers of this many documents on their way are remembered per tab; a page with more
/// frames loading at once than this has some of them judged by their address alone.
const MAX_ANSWERED: usize = 32;
/// The name of the function the observer script reports through.
pub(crate) const BINDING: &str = "__budeulBrowserChanged";

/// The longest the observer script holds a report back; an age above it is not believed.
pub(crate) const REPORT_HOLD: Duration = Duration::from_millis(150);
/// Bits of an observer report.
const REPORT_DOM: u32 = 1;
const REPORT_SCROLL: u32 = 2;
/// What the browser does about input by itself: the focus moved, a style ran out.
const REPORT_FEEDBACK: u32 = 4;
// These bits are additional readiness hints. DOM/cache invalidation above is unconditional.
const REPORT_CLASSIFIED: u32 = 8;
const REPORT_CONTENT: u32 = 16;
const REPORT_LOADING: u32 = 32;
const REPORT_UNCERTAIN: u32 = 64;
const REPORT_PLAIN_TEXT: u32 = 128;
const REPORT_NEW_REGION_MESSAGE: u32 = 256;
// UI validation is a current-state sample separate from the mutation flags
// accumulated during a report interval.
const REPORT_UI_CHECKING: u32 = 512;
const REPORT_UI_CHECKED: u32 = 1024;
const REPORT_STATIC_PAGE: u32 = 2048;
const REPORT_NATIVE_VALUE: u32 = 4096;
const REPORT_LARGE_PAGE: u32 = 8192;
const REPORT_CONTROL_DISABLED: u32 = 16384;
const REGION_MESSAGE_WINDOW: Duration = Duration::from_secs(2);

/// Counters that change when the page does; a capture is as fresh as the stamp it was taken
/// with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Stamp {
    /// A frame got a new document, or a frame came or went.
    pub doc: u64,
    /// The page's observer reported that the DOM, a value or the focus changed.
    pub dom: u64,
    /// Desktop title notifications may arrive during an in-flight observation.
    pub title: u64,
    pub scroll: u64,
    /// A resource that can move things (a style sheet, an image, a font) finished loading.
    pub layout: u64,
    /// The agent did something to the page.
    pub input: u64,
}

impl Stamp {
    /// Whether the outline's structure is the same as at `other`.
    pub fn same_structure(&self, other: &Stamp) -> bool {
        self.doc == other.doc && self.dom == other.dom && self.title == other.title
    }

    pub fn same_title(&self, other: &Stamp) -> bool {
        self.doc == other.doc && self.title == other.title
    }
}

/// A binding may report readiness only in the isolated context established for this
/// frame's current document. The world cached for addressing elements can predate a commit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DocumentObserver {
    context: ExecutionContextId,
    pub loading: bool,
    pub checking: bool,
    pub static_page: bool,
    pub large_at: Option<Instant>,
    pub disabled_since: Option<Instant>,
    pub last_content: Option<Instant>,
    pub region_message: Option<RegionMessage>,
}

/// The first time this message was observable and its fixed ambiguity limit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RegionMessage {
    pub since: Instant,
    pub until: Instant,
}

impl DocumentObserver {
    fn region_message(&mut self, bits: u32, remaining: Option<Duration>) {
        let Some(remaining) = remaining.filter(|value| !value.is_zero()) else {
            self.region_message = None;
            return;
        };
        let now = Instant::now();
        let until = now + remaining.min(REGION_MESSAGE_WINDOW);
        // Repeated reports can shorten the remaining budget. Only a new visible
        // transition can extend it; unrelated activity never restarts the deadline.
        if bits & REPORT_NEW_REGION_MESSAGE != 0
            || self.region_message.is_none_or(|old| until < old.until)
        {
            let since = until.checked_sub(REGION_MESSAGE_WINDOW).unwrap_or(now);
            self.region_message = Some(RegionMessage { since, until });
        }
    }
}

#[derive(Debug)]
pub(crate) struct Frame {
    pub parent: Option<Arc<str>>,
    /// The session that speaks for the frame: the tab's, or the frame's own when it runs in
    /// another process.
    pub session: SessionId,
    /// Chromium's id of the frame's document; empty until it is known.
    pub loader: Box<str>,
    pub url: String,
    /// The driver's number of the frame's document: new for every committed navigation.
    pub doc: u64,
    /// The document's `load` event has fired.
    pub loaded: bool,
    /// A navigation was asked for or started and has not committed, failed or stopped.
    pub pending: bool,
    /// The observer script's JavaScript world in this document, once asked for.
    pub world: Option<ExecutionContextId>,
    pub observer: Option<DocumentObserver>,
    /// The frame element in the parent's document, for a frame in another process.
    pub owner: Option<BackendNodeId>,
    /// The document is at an address this browser does not open (see [`address::refused`]):
    /// nothing of it is read. Only a frame inside a page stays in this state; a tab whose
    /// top document is refused is sent to `about:blank`.
    pub refused: bool,
}

#[derive(Debug)]
struct Request {
    at: Instant,
    frame: Option<Arc<str>>,
    loader: Box<str>,
    /// Fetch or XHR. No URL, headers or response body are needed.
    data: bool,
    /// The request of a navigation: its id is the id of the document it loads.
    document: bool,
    /// Its arrival can move things on the page.
    layout: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Dialog {
    pub open: OpenDialog,
    /// The session the dialog was announced on, which also answers it.
    pub session: SessionId,
    /// The model's event number when it opened, which tells it from the next dialog.
    pub opened: u64,
    /// The frame whose document raised it, when the browser said and the frame is known.
    pub frame: Option<Arc<str>>,
    /// The element the step acted on that was running when it opened.
    pub opener: Option<Opener>,
}

/// How far up the frames around a frame are followed.
const MAX_FRAME_DEPTH: usize = 32;

/// The element a step acted on, kept for the dialog it may open: an approval of the
/// dialog's answer is bound to it, and a person is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opener {
    pub role: String,
    pub name: String,
    pub text: String,
    pub context: Option<String>,
    /// The driver's number of its document and the browser's number of the element.
    pub doc: u64,
    pub node: i64,
}

/// What `Network.requestWillBeSent` says beyond what the driver's protocol types read.
#[derive(serde::Deserialize)]
struct Sent<'a> {
    #[serde(borrow)]
    request: SentRequest<'a>,
}

#[derive(serde::Deserialize)]
struct SentRequest<'a> {
    #[serde(borrow)]
    method: std::borrow::Cow<'a, str>,
}

/// What `Network.responseReceived` says beyond that: how the server answered.
#[derive(serde::Deserialize)]
struct Got<'a> {
    #[serde(borrow)]
    response: GotResponse<'a>,
}

#[derive(serde::Deserialize)]
struct GotResponse<'a> {
    #[serde(default)]
    status: u16,
    #[serde(borrow, default)]
    headers: HashMap<std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>>,
}

impl Got<'_> {
    fn answered(&self) -> Answered {
        let (name, value) = CHALLENGE_HEADER;
        let challenge = self.response.headers.iter().any(|(header, said)| {
            header.eq_ignore_ascii_case(name) && said.trim().eq_ignore_ascii_case(value)
        });
        Answered {
            status: self.response.status,
            challenge,
        }
    }
}

/// What the model knows of a bot check on a tab without reading its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BotCheck {
    /// The tab shows one: whose it is.
    Shown(&'static str),
    None,
    /// The page has to be read to know.
    Unread,
}

/// The answer to the request of a document, kept until the document commits.
#[derive(Debug)]
struct DocumentAnswer {
    loader: Box<str>,
    /// The address of the server that answered, when one did.
    server: Option<Box<str>>,
    answered: Answered,
}

/// What `Page.javascriptDialogOpening` says beyond that.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenedIn<'a> {
    #[serde(borrow, default)]
    frame_id: Option<std::borrow::Cow<'a, str>>,
}

/// The last document the top frame committed.
#[derive(Debug)]
struct Landed {
    /// The model's event number of the commit.
    seq: u64,
    /// The top document or route immediately before this commit.
    from: u64,
    url: String,
    /// Why the address could not be loaded, when Chromium committed its error page instead.
    failed: Option<String>,
}

/// A new document of the top frame, or a new address of the document it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Commit {
    pub url: String,
    pub within: bool,
}

/// What happened to the navigation of a tab's top frame since some moment. The frames inside
/// it are not part of this: what they load is activity of the page, and no step waits for
/// more of it than the quiet window (see `crate::settle`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NavSince {
    /// The top frame is on its way elsewhere: asked or started, and not yet committed, failed
    /// or given up.
    pub pending: bool,
    /// Where the top frame went: its new document, or without one the new address of the
    /// document it has.
    pub commit: Option<Commit>,
    /// The address that could not be loaded, and why; Chromium shows its error page instead.
    pub failed: Option<(String, String)>,
    /// The top frame committed a document at an address this browser does not open, and the
    /// tab was sent to `about:blank`: the address, and why it is refused.
    pub refused: Option<(String, String)>,
}

/// A tab whose top frame committed a document at an address this browser does not open
/// (design §8.6). The tab is sent to `about:blank` at once, and until that is there
/// nothing of the tab is read.
#[derive(Debug)]
pub(crate) struct Blocked {
    /// The model's event number of the commit.
    seq: u64,
    pub url: String,
    /// Why the address is refused, as `blocked_url` says it.
    pub why: String,
    /// The `about:blank` that took its place has committed.
    blank: bool,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "separate facts about a tab, none a state of another"
)]
pub(crate) struct Tab {
    pub id: TabId,
    pub target: Box<str>,
    /// Chromium window id for a native desktop tab.
    pub window: Option<i64>,
    pub session: SessionId,
    pub opener: Option<TabId>,
    /// The origin of the page that opened the tab, as it was then.
    pub opened_by: Option<String>,
    /// The navigation request of the top frame that is on its way and sends a form (POST):
    /// the id of the document it loads.
    posting: Option<Box<str>>,
    /// The top document came from a form that was sent (it was loaded by POST): a reload
    /// would send the form again.
    pub posted: bool,
    /// Attached while the driver was opening a tab: the driver's own, or a popup that came at
    /// the same moment. Decided when the driver's tab is known.
    unclaimed: bool,
    /// The session is set up: events flow and the observer script is in.
    pub ready: bool,
    /// A top-level load replayed at attachment, possibly before the frame tree
    /// identifies that document. Only used until the first observed navigation.
    initial_load: Option<Box<str>>,
    pub title: String,
    pub frames: HashMap<Arc<str>, Frame>,
    /// The id of the top frame, which is the target's id.
    pub main: Arc<str>,
    pub recording: Option<crate::diagnostics::Recording>,
    /// Historical hint for this document's timing data, never a live rule.
    pub simulated_latency_ms: Option<u16>,
    pub reloads: Option<Box<crate::diagnostics::ReloadSeries>>,
    pub page_context: Option<ExecutionContextId>,
    requests: HashMap<Box<str>, Request>,
    pub dialog: Option<Dialog>,
    /// Releases to send when the dialog has closed; see [`Unreleased`].
    unreleased: Vec<Unreleased>,
    pub file_chooser: bool,
    pub stamp: Stamp,
    /// When the network or the DOM last did something.
    pub activity: Instant,
    /// Last content/network activity affecting adaptive observation. Decorative mutations
    /// still advance activity and cache stamps.
    pub read_activity: Instant,
    /// A response can finish before the script publishes its data.
    pub last_data_request: Option<Instant>,
    pub content_updates: u64,
    pub native_values: u64,
    pub plain_updates: u64,
    pub plain_at: Instant,
    /// Only a report which was itself uncertain extends this fallback interval.
    pub unclassified_at: Option<Instant>,
    /// The most recent same-document navigation in this document.
    pub route_started: Option<Instant>,
    /// How often they did; a step compares the number with the one before its action.
    pub stirs: u64,
    /// How often of those the page did something of its own: a request, a change of what
    /// it shows, a new address. Not what the browser does about input by itself (the focus
    /// moves, a style runs out). A step whose number is still the one from before its
    /// action has seen nothing of the page's answer yet.
    pub changes: u64,
    /// The top frame's last document and, after it, its last new address within a document.
    /// Two fields and no log: nothing a page or its frames do can push them out.
    landed: Option<Landed>,
    moved: Option<(u64, String)>,
    /// Why the request of the top frame's navigation failed, until its error page commits.
    failing: Option<String>,
    /// Where the top frame was last asked to go.
    going_to: String,
    /// Number of pending-page notices for this top navigation, capped at two.
    /// Used only to word the next observation, never to stop a load or refuse a read.
    pending_notices: u8,
    /// A read that met a pending top-level navigation may outlive its commit.
    response_read: ResponseRead,
    /// How the requests of the last documents were answered, until the document commits. A
    /// handful: one per navigation under way.
    answered: VecDeque<DocumentAnswer>,
    /// How the server answered for the top document the tab shows; nothing for a document
    /// that came without an answer the driver saw.
    pub answer: Answered,
    /// Set while the tab shows the `about:blank` it was sent to instead of a refused
    /// document, and from the moment that document committed.
    pub blocked: Option<Blocked>,
    pub capture: Option<Capture>,
    /// A person typed into the browser and the tab has not loaded a new page since: what
    /// they typed may still be on the screen, and no picture of it is kept.
    pub person_typed: bool,
    /// The navigation of the top frame that is under way shows a document again (a reload,
    /// a step in the history): the browser puts back what its fields held.
    restoring: bool,
    /// Whether the policy keeps pictures of this tab's documents out of the trace, as asked
    /// when the documents were those of the stamp's `doc`.
    pub no_pictures: Option<(u64, bool)>,
}

/// The picture of the screen as an `act` left it, for the next `act` that finds the screen
/// the same: it is that call's picture of the screen before.
#[derive(Debug)]
pub(crate) struct LeftScreen {
    pub tab: TabId,
    /// The tab's stamp when the picture was asked for.
    pub stamp: Stamp,
    pub picture: crate::Picture,
}

impl Tab {
    pub fn url(&self) -> &str {
        self.frames.get(&self.main).map_or("", |frame| &frame.url)
    }

    pub fn main_frame(&self) -> Option<&Frame> {
        self.frames.get(&self.main)
    }

    /// Address changes in child frames do not establish a new top-level location.
    pub(crate) fn location_id(&self) -> u64 {
        self.moved.as_ref().map_or_else(
            || self.main_frame().map_or(0, |frame| frame.doc),
            |(seq, _)| *seq,
        )
    }

    pub(crate) fn replaced_location(&self, from: u64) -> bool {
        self.moved.is_none()
            && self.landed.as_ref().is_some_and(|landed| {
                landed.from == from && landed.failed.is_none() && self.location_id() == landed.seq
            })
    }

    /// None of these observations or handles belongs to the next document.
    fn reset_main_document(&mut self) {
        self.page_context = None;
        self.simulated_latency_ms = None;
        self.reloads = None;
        self.route_started = None;
        self.initial_load = None;
        self.capture = None;
        self.file_chooser = false;
        self.title.clear();
    }

    /// A fast popup can already be loaded when its session attaches. The
    /// frame tree alone only guesses at load, so require the matching event
    /// before accepting its initial web document without a navigation.
    pub fn popup_ready(&self) -> bool {
        let Some(frame) = self.main_frame() else {
            return false;
        };
        if !self.ready || frame.pending || !frame.loaded {
            return false;
        }
        self.landed.is_some()
            || (self.moved.is_none()
                && self.initial_load.as_deref() == Some(&*frame.loader)
                && (frame.url.starts_with("https://") || frame.url.starts_with("http://")))
    }

    /// The origin `frame` acts under: its own, or for a document without one
    /// (`about:blank`, `srcdoc`) that of the nearest frame around it that has one.
    fn origin_of(&self, frame: &str) -> String {
        let mut at = self.frames.get(frame);
        for _ in 0..MAX_FRAME_DEPTH {
            let Some(frame) = at else { break };
            let own = address::own_origin(&frame.url);
            if !own.is_empty() {
                return own;
            }
            at = frame
                .parent
                .as_ref()
                .and_then(|parent| self.frames.get(parent));
        }
        self.opened_by.clone().unwrap_or_default()
    }

    /// The origins of the frames that hold what is in `frame`: from `frame` itself out to
    /// the frame right under the top page. Empty for the top document.
    pub fn frames_around(&self, frame: &str) -> Vec<String> {
        let mut origins = Vec::new();
        let mut at = self.frames.get_key_value(frame);
        for _ in 0..MAX_FRAME_DEPTH {
            let Some((id, frame)) = at else { break };
            if **id == *self.main {
                break;
            }
            origins.push(self.origin_of(id));
            at = frame
                .parent
                .as_ref()
                .and_then(|parent| self.frames.get_key_value(parent));
        }
        origins
    }

    /// The frame that the frame element `node` of the document in `frame` holds.
    pub fn frame_held_by(&self, frame: &str, node: i64) -> Option<&Arc<str>> {
        self.frames
            .iter()
            .find(|(_, held)| held.owner == Some(node) && held.parent.as_deref() == Some(frame))
            .map(|(id, _)| id)
    }

    /// For a page without an origin of its own: the origin it acts under, which is the
    /// one written in a `blob:` address or else that of the page that opened it.
    pub fn opener_origin(&self) -> Option<String> {
        let url = self.url();
        if url.is_empty() || url.starts_with("http://") || url.starts_with("https://") {
            return None;
        }
        Some(address::own_origin(url))
            .filter(|own| !own.is_empty())
            .or_else(|| self.opened_by.clone())
    }

    /// The address the top frame is on its way to, while the answer is awaited. Chromium
    /// holds every command to a page in that state until the navigation commits, fails or is
    /// stopped (156: `Runtime.evaluate` sent 1 s into a 6 s response was answered 5.0 s later,
    /// from a second session too; `Page.stopLoading` was answered in 10 ms).
    ///
    /// A tab whose top document was refused waits in the same way for the `about:blank` it
    /// was sent to, whatever its frame says: nothing of the refused document is read.
    pub fn waiting_for(&self) -> Option<&str> {
        if self.blocked.as_ref().is_some_and(|blocked| !blocked.blank) {
            return Some(address::BLANK);
        }
        self.main_frame()
            .filter(|frame| frame.pending)
            .map(|_| &*self.going_to)
    }

    /// Advance only when returning a pending observation for the same navigation.
    pub fn note_pending(&mut self, url: &str) -> u8 {
        if self.waiting_for() != Some(url) {
            return 0;
        }
        let prior = self.pending_notices;
        self.pending_notices = (prior + 1).min(2);
        prior
    }

    /// Why the tab is empty, for as long as it shows the empty page it was sent to.
    pub fn blocked_note(&self) -> Option<String> {
        self.blocked.as_ref().map(|blocked| {
            format!(
                "this tab went to {}: {}; it shows about:blank instead",
                blocked.url, blocked.why
            )
        })
    }

    /// The address rule for the top document that just committed at `url`. `true`: it is
    /// refused, and the tab is to be sent to the empty page in its place.
    fn judge(&mut self, seq: u64, url: &str, refused: Option<String>) -> bool {
        match (&mut self.blocked, refused) {
            (blocked, Some(why)) => {
                *blocked = Some(Blocked {
                    seq,
                    url: url.to_owned(),
                    why,
                    blank: false,
                });
                address::BLANK.clone_into(&mut self.going_to);
                true
            }
            // The empty page the tab was sent to: it stays the reason the tab is empty.
            (Some(blocked), None) if !blocked.blank && url == address::BLANK => {
                blocked.blank = true;
                false
            }
            (blocked, None) => {
                *blocked = None;
                false
            }
        }
    }

    /// Whether `id` is a frame in a process of its own that is on its way elsewhere: its
    /// session answers nothing until then, while the page around it does (156: 4.5 s for the
    /// frame's session, 10 ms for the parent's).
    pub fn held(&self, id: &str) -> bool {
        self.frames.get(id).is_some_and(|frame| {
            let own_process = frame
                .parent
                .as_ref()
                .and_then(|parent| self.frames.get(parent))
                .is_some_and(|parent| parent.session != frame.session);
            frame.pending && own_process
        })
    }

    /// Whether `id` is a frame inside the page that has no document of its own yet and is on
    /// its way to its first: put into the page a moment ago, and its server has not answered.
    /// Until then it sits in its parent's process with the empty document every frame begins
    /// with, and there is nothing in it to read.
    pub fn arriving(&self, id: &str) -> bool {
        self.frames.get(id).is_some_and(|frame| {
            frame.parent.is_some()
                && frame.pending
                && (frame.url.is_empty() || frame.url == address::BLANK)
        })
    }

    /// Whether a session answers nothing for now because one of its frames is on its way
    /// elsewhere.
    pub fn session_held(&self, session: &SessionId) -> bool {
        *session != self.session
            && self
                .frames
                .values()
                .any(|frame| frame.pending && frame.session == *session)
    }

    /// How many frames are held.
    pub fn held_frames(&self) -> usize {
        self.frames.keys().filter(|id| self.held(id)).count()
    }

    /// The frames in an order that has every parent before its children, the top frame first.
    pub fn frames_in_order(&self) -> Vec<&Arc<str>> {
        if !self.frames.contains_key(&self.main) {
            return Vec::new();
        }
        let mut children: HashMap<&str, Vec<&Arc<str>>> = HashMap::new();
        for (id, frame) in &self.frames {
            if id != &self.main
                && let Some(parent) = frame.parent.as_deref()
            {
                children.entry(parent).or_default().push(id);
            }
        }
        // Only traverse descendants of the current main frame. Detached
        // subtrees (including transient cycles) have no place in the outline.
        let mut order = Vec::with_capacity(self.frames.len());
        order.push(&self.main);
        let mut next = 0;
        while next < order.len() {
            if let Some(mut group) = children.remove(order[next].as_ref()) {
                group.sort_unstable();
                order.extend(group);
            }
            next += 1;
        }
        order
    }

    /// When the tab can first count as quiet for `window`: no request younger than
    /// [`STREAM_AFTER`] in flight and nothing happening for that long. `None` when it is quiet
    /// now.
    pub fn busy_until(&self, now: Instant, window: Duration) -> Option<Instant> {
        self.requests_until(now, self.activity + window)
    }

    /// Whether a request that began after `at` has no answer yet, however long it takes.
    pub fn waits_since(&self, at: Instant) -> bool {
        self.requests.values().any(|request| request.at >= at)
    }

    pub fn waits_for_main_data_since(&self, at: Instant) -> bool {
        self.main_frame().is_some_and(|main| {
            self.requests.values().any(|r| {
                r.data
                    && r.at >= at
                    && r.frame.as_ref() == Some(&self.main)
                    && r.loader == main.loader
            })
        })
    }

    pub fn requests_until(&self, now: Instant, mut until: Instant) -> Option<Instant> {
        for request in self.requests.values() {
            let stream_at = request.at + STREAM_AFTER;
            if stream_at > now {
                until = until.max(stream_at);
            }
        }
        (until > now).then_some(until)
    }

    fn observer_readiness(
        &mut self,
        bits: u32,
        at: Instant,
        session: &str,
        world: Option<ExecutionContextId>,
        region_remaining: Option<Duration>,
    ) {
        let observer = self
            .frames
            .values_mut()
            .filter(|frame| frame.session.as_str() == session)
            .filter_map(|frame| frame.observer.as_mut())
            .find(|observer| Some(observer.context) == world);
        let uncertain = bits & REPORT_UNCERTAIN != 0;
        if bits & REPORT_CLASSIFIED == 0 || uncertain || observer.is_none() {
            self.unclassified_at = Some(self.unclassified_at.map_or(at, |last| last.max(at)));
        }
        let Some(observer) = observer.filter(|_| bits & REPORT_CLASSIFIED != 0) else {
            // DOM stamps were still invalidated by the caller. No content/loading from
            // an old or unidentified context can qualify the current document's answer.
            return;
        };
        observer.region_message(bits, region_remaining);
        if bits & REPORT_LARGE_PAGE != 0 {
            observer.large_at = Some(at);
        }
        if bits & REPORT_CONTROL_DISABLED != 0 {
            observer.disabled_since.get_or_insert(at);
        } else if observer.disabled_since.take().is_some() {
            // Re-enabling can precede the update of the result panel.
            self.read_activity = self.read_activity.max(at);
        }
        let checked = bits & REPORT_UI_CHECKED != 0;
        // Only a checked load report can grant the short first-read
        // window. The next uncertain or meaningful update revokes it.
        if !checked || bits & (REPORT_UNCERTAIN | REPORT_LOADING | REPORT_UI_CHECKING) != 0 {
            observer.static_page = false;
        } else if bits & (REPORT_CONTENT | REPORT_PLAIN_TEXT | REPORT_STATIC_PAGE) != 0 {
            observer.static_page = bits & REPORT_STATIC_PAGE != 0;
        }
        // Keep native state separate. An intervening mutation can invalidate
        // this hint while the action is still waiting for its observation.
        if observer.static_page && bits & REPORT_NATIVE_VALUE != 0 {
            self.native_values += 1;
            self.read_activity = self.read_activity.max(at);
        }
        if bits & REPORT_CONTENT != 0 && !uncertain {
            self.content_updates += 1;
            self.read_activity = self.read_activity.max(at);
            observer.last_content = Some(at);
        }
        if bits & REPORT_PLAIN_TEXT != 0 && !uncertain {
            self.plain_updates += 1;
            self.plain_at = self.plain_at.max(at);
        }
        let busy = bits & REPORT_LOADING != 0;
        observer.checking = bits & REPORT_UI_CHECKING != 0;
        if observer.loading != busy && (busy || checked || !uncertain) {
            observer.loading = busy;
            self.read_activity = self.read_activity.max(at);
        }
    }

    /// What happened to the navigation of the top frame after event number `since`.
    pub fn nav_since(&self, since: u64) -> NavSince {
        let mut nav = NavSince {
            // The top frame on its way elsewhere counts whoever sent it and whenever: the
            // answer to a `beforeunload` dialog lets a navigation an earlier step asked for
            // go on.
            pending: self.waiting_for().is_some(),
            refused: self
                .blocked
                .as_ref()
                .filter(|blocked| blocked.seq > since)
                .map(|blocked| (blocked.url.clone(), blocked.why.clone())),
            ..NavSince::default()
        };
        match self.landed.as_ref().filter(|landed| landed.seq > since) {
            Some(Landed {
                url,
                failed: Some(why),
                ..
            }) => nav.failed = Some((url.clone(), why.clone())),
            // A new document says more than an address it took afterwards.
            Some(landed) => {
                nav.commit = Some(Commit {
                    url: landed.url.clone(),
                    within: false,
                });
            }
            None => {
                nav.commit = self
                    .moved
                    .as_ref()
                    .filter(|(seq, _)| *seq > since)
                    .map(|(_, url)| Commit {
                        url: url.clone(),
                        within: true,
                    });
            }
        }
        nav
    }

    /// The agent did something to the tab: what follows counts from now, and a capture taken
    /// before it is checked against the page before it is used again.
    pub fn acted(&mut self) {
        self.activity = Instant::now();
        self.read_activity = self.activity;
        self.stamp.input += 1;
    }

    /// The network or the DOM did something at `at`.
    fn stir(&mut self, at: Instant) {
        self.read_activity = self.read_activity.max(at);
        self.feedback(at);
        self.changes += 1;
    }

    /// The browser did at `at` what it does about input by itself: the page is not quiet,
    /// and has not answered either.
    fn feedback(&mut self, at: Instant) {
        self.activity = self.activity.max(at);
        self.stirs += 1;
    }

    /// Whose bot check or block page the tab shows, as far as that is known without reading
    /// the page.
    ///
    /// Known from the answer to the top document, and from the tab's last capture while
    /// nothing moved since it was taken. After that a page still is what it was by its
    /// title and its words, and only a check in a frame can have come into view: a page
    /// without such a frame shows none. A tab on its way to another document is not read.
    pub fn check_known(&self) -> BotCheck {
        let known = |whose: Option<&'static str>| whose.map_or(BotCheck::None, BotCheck::Shown);
        if let Some(whose) = self.answer.check() {
            return BotCheck::Shown(whose);
        }
        if self.waiting_for().is_some() {
            return BotCheck::None;
        }
        let Some(capture) = self.capture.as_ref() else {
            return BotCheck::Unread;
        };
        let (was, now) = (&capture.stamp, &self.stamp);
        if was.doc != now.doc {
            return BotCheck::Unread;
        }
        if was.dom == now.dom && was.scroll == now.scroll && was.layout == now.layout {
            return known(capture.tree.check());
        }
        let mut inside = self.frames.values();
        let framed = inside.any(|frame| crate::tree::check_frame(&frame.url).is_some());
        // A page that was a check is read again before a step is refused for it.
        if capture.tree.check().is_some() || framed {
            BotCheck::Unread
        } else {
            BotCheck::None
        }
    }

    /// Whether the top frame's document has fired `load`.
    pub fn loaded(&self) -> bool {
        self.main_frame().is_none_or(|frame| frame.loaded)
    }

    /// The topmost frame that `session` speaks for.
    fn root_of_session(&self, session: &str) -> Option<Arc<str>> {
        self.frames
            .iter()
            .find(|(_, frame)| {
                frame.session.as_str() == session
                    && frame
                        .parent
                        .as_ref()
                        .and_then(|parent| self.frames.get(parent))
                        .is_none_or(|parent| parent.session.as_str() != session)
            })
            .map(|(id, _)| Arc::clone(id))
    }

    fn frame_key(&self, id: &str) -> Option<Arc<str>> {
        self.frames
            .get_key_value(id)
            .map(|(key, _)| Arc::clone(key))
    }

    /// Removes a frame and the frames inside it; returns the numbers of their documents.
    /// Documents of the child frames lost when this frame commits another document.
    fn remove_children(&mut self, id: &Arc<str>) -> Vec<u64> {
        let mut gone = Vec::new();
        let children: Vec<_> = self
            .frames
            .iter()
            .filter(|(_, frame)| frame.parent.as_ref() == Some(id))
            .map(|(child, _)| Arc::clone(child))
            .collect();
        for child in children {
            gone.extend(self.remove_frame(&child));
        }
        gone
    }

    fn remove_frame(&mut self, id: &str) -> Vec<u64> {
        let mut gone = Vec::new();
        let mut queue = vec![id.to_owned()];
        while let Some(id) = queue.pop() {
            if let Some(frame) = self.frames.remove(id.as_str()) {
                gone.push(frame.doc);
            }
            queue.extend(
                self.frames
                    .iter()
                    .filter(|(_, frame)| frame.parent.as_deref() == Some(id.as_str()))
                    .map(|(child, _)| child.to_string()),
            );
        }
        gone
    }
}

/// Something that happened in the browser, kept for the `[events]` line of the next `act`.
#[derive(Debug, Clone)]
pub(crate) enum Note {
    Popup(TabId),
    TabClosed(TabId),
    Dialog {
        kind: DialogKind,
        message: String,
    },
    Download {
        file: String,
    },
    FileChooser,
    /// A tab was sent to `about:blank` instead of the refused address its page went to.
    Blocked {
        tab: TabId,
        url: String,
    },
}

/// What the dispatcher must do after an event was applied.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FollowUp {
    None,
    /// A tab or an out-of-process frame was attached: set its session up, then let it run.
    SetUp {
        session: SessionId,
        waiting: bool,
    },
    /// A target the driver does not track waits for the debugger: let it run.
    Resume(SessionId),
    /// A tab committed a document at an address this browser does not open: send it to
    /// `about:blank`.
    Blank(SessionId),
}

pub(crate) struct State {
    pub cdp: Option<Cdp>,
    /// Dropping the sender retires this generation even on a silent transport.
    dispatch: Option<oneshot::Sender<()>>,
    /// A desktop CDP connection may precede its restored tabs. Once ready, a
    /// later tab close must not put callers back into the startup wait.
    pub desktop_ready: bool,
    /// Native Chromium receives the person's input without a driver request.
    native_human: bool,
    /// Grows with every browser the driver is attached to.
    pub generation: u64,
    /// Grows with every event that changes a tab; documents take their numbers from it.
    pub seq: u64,
    pub tabs: BTreeMap<TabId, Tab>,
    sessions: HashMap<Box<str>, TabId>,
    /// The tab a call without `tab` means.
    pub active: Option<TabId>,
    /// The tab Chromium shows, as far as the driver knows.
    pub front: Option<TabId>,
    pub next_tab: u64,
    /// Tabs the driver is opening right now (`Target.createTarget` not yet answered).
    creating: u32,
    /// Targets the driver opened whose session has not been announced yet.
    own_targets: Vec<Box<str>>,
    /// The round trips whose answers the dispatcher has passed, newest last.
    marks: VecDeque<u64>,
    notes: VecDeque<Note>,
    /// How many notes were ever made; a step compares the number with the one before its
    /// action.
    pub noted: u64,
    pub refs: RefTable,
    pub next_snapshot: u64,
    pub cuts: CutStore,
    /// The call that has the browser now; it ends when the browser goes away.
    pub call: Option<(nb_api::ToolName, Cancel)>,
    pub native_activity: Option<crate::desktop::Activity>,
    /// The element the running `act` step acts on: a dialog that opens now is its doing.
    pub acting: Option<Opener>,
    /// The screen as the last `act` left it.
    pub left: Option<LeftScreen>,
    pub visual: Option<crate::picture::Screen>,
    /// Whether this machine's own loopback is opened, as for `goto`
    /// ([`crate::Options::allow_loopback`]).
    allow_loopback: bool,
    intranet: address::Intranet,
    /// The session of a tab the event just applied sent to `about:blank`.
    to_blank: Option<SessionId>,
    /// The releases the event just applied set free, with their tab's session: its dialog
    /// closed.
    to_release: Option<(SessionId, Vec<Unreleased>)>,
    /// A time a person had the browser that the driver has heard of and no call of the agent
    /// has been told yet: a preflight, which is not the agent's, was the first to come after
    /// it.
    pub unsaid: Option<nb_api::control::HumanSpan>,
}

impl State {
    pub fn new(
        next_ref: u64,
        next_snapshot: u64,
        next_tab: u64,
        allow_loopback: bool,
        intranet: address::Intranet,
    ) -> Self {
        Self {
            cdp: None,
            dispatch: None,
            desktop_ready: false,
            native_human: false,
            generation: 0,
            seq: 0,
            tabs: BTreeMap::new(),
            sessions: HashMap::new(),
            active: None,
            front: None,
            next_tab: next_tab.max(1),
            creating: 0,
            own_targets: Vec::new(),
            marks: VecDeque::new(),
            notes: VecDeque::new(),
            noted: 0,
            refs: RefTable::starting_at(next_ref),
            next_snapshot: next_snapshot.max(1),
            cuts: CutStore::default(),
            call: None,
            native_activity: None,
            acting: None,
            left: None,
            visual: None,
            allow_loopback,
            intranet,
            to_blank: None,
            to_release: None,
            unsaid: None,
        }
    }

    /// Keeps the release of a press that opened a dialog in `tab` until the dialog closes.
    /// `false` when no dialog is open there any more: the release can go out now.
    pub fn keep_release(&mut self, tab: TabId, release: Unreleased) -> bool {
        match self.tabs.get_mut(&tab) {
            Some(tab) if tab.dialog.is_some() => {
                if tab.unreleased.len() < MAX_UNRELEASED {
                    tab.unreleased.push(release);
                }
                true
            }
            _ => false,
        }
    }

    /// The releases a dialog that closed set free, to be sent to the session; see
    /// [`Unreleased`]. The dispatcher takes them after every event.
    pub fn take_releases(&mut self) -> Option<(SessionId, Vec<Unreleased>)> {
        self.to_release.take()
    }

    /// Starts over with a new browser: every tab, ref and capture of the old one is gone.
    pub fn attach(&mut self, cdp: Cdp) -> (u64, oneshot::Receiver<()>) {
        self.detach();
        let (dispatch, retired) = oneshot::channel();
        self.dispatch = Some(dispatch);
        self.cdp = Some(cdp);
        (self.generation, retired)
    }

    /// The browser is gone.
    pub fn detach(&mut self) {
        self.dispatch = None;
        self.native_activity = None;
        if let Some((_, call)) = self.call.take() {
            call.browser_gone();
        }
        self.cdp = None;
        self.desktop_ready = false;
        self.left = None;
        self.generation += 1;
        self.tabs.clear();
        self.sessions.clear();
        self.active = None;
        self.front = None;
        self.creating = 0;
        self.own_targets.clear();
        self.marks.clear();
        self.notes.clear();
        self.refs.forget_all();
        self.cuts.clear();
    }

    /// The native app delivers input outside CDP. A person can edit any open
    /// tab, or a document created while they hold the browser. Protect those
    /// pages even between hand-back and the next tool call.
    pub fn native_control(&mut self, held: bool) {
        self.native_human = held;
        if held {
            self.left = None;
            for tab in self.tabs.values_mut() {
                tab.person_typed = true;
            }
        }
    }

    /// A person had the browser, or had paused the agent: what the agent knew of the pages is
    /// from before that time. Every ref dies, with the outlines kept for reading on and the
    /// captures; what happened in the browser meanwhile (a dialog's message, a download's
    /// name) is a person's business and is not reported; and which tab the browser shows is
    /// not known any more. When the person `held` the browser, they may have typed into any
    /// tab that is open: no picture of it is kept until it has loaded a new page.
    pub fn person_drove(&mut self, held: bool) {
        self.native_activity = None;
        self.visual = None;
        self.refs.forget_all();
        self.cuts.clear();
        self.notes.clear();
        self.front = None;
        self.left = None;
        for tab in self.tabs.values_mut() {
            tab.capture = None;
            tab.person_typed |= held;
        }
    }

    pub fn bump(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    pub fn tab_of_session(&self, session: &str) -> Option<TabId> {
        self.sessions.get(session).copied()
    }

    pub fn tab_of_target(&self, target: &str) -> Option<TabId> {
        self.tabs
            .values()
            .find(|tab| &*tab.target == target)
            .map(|tab| tab.id)
    }

    /// Whether the dispatcher has passed the answer of round trip `mark`, and with it every
    /// event the browser sent before that answer.
    pub fn passed(&self, mark: u64) -> bool {
        self.marks.contains(&mark)
    }

    /// The driver is about to open a tab: a tab that appears from now on may be that one.
    pub fn opening(&mut self) {
        self.creating += 1;
    }

    /// The driver's `Target.createTarget` was answered, with the new target's id or not at
    /// all. Returns the tab when its session is known already. Any other tab that appeared in
    /// the meantime was opened by a page.
    pub fn opened(&mut self, target: Option<&str>) -> Option<TabId> {
        self.creating = self.creating.saturating_sub(1);
        let tab = target.and_then(|target| self.tab_of_target(target));
        match (tab, target) {
            (Some(tab), _) => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    tab.unclaimed = false;
                }
            }
            (None, Some(target)) => self.own_targets.push(target.into()),
            (None, None) => {}
        }
        if self.creating == 0 {
            let popups: Vec<TabId> = self
                .tabs
                .values_mut()
                .filter_map(|tab| std::mem::take(&mut tab.unclaimed).then_some(tab.id))
                .collect();
            for popup in popups {
                self.note(Note::Popup(popup));
            }
        }
        tab
    }

    /// The tabs the page events noted so far say were opened by pages and are still open.
    pub fn noted_popups(&self) -> impl Iterator<Item = &Tab> {
        self.notes.iter().filter_map(|note| match note {
            Note::Popup(tab) => self.tabs.get(tab),
            _ => None,
        })
    }

    /// Forgets the refs into documents that no tab has any more. A document takes its refs
    /// with it when it goes; this is for refs that were issued after that, from a capture
    /// taken while the document went.
    pub fn forget_refs_of_gone_docs(&mut self) {
        let live: std::collections::HashSet<u64> = self
            .tabs
            .values()
            .flat_map(|tab| tab.frames.values().map(|frame| frame.doc))
            .collect();
        self.refs.forget_docs(|doc| !live.contains(&doc));
    }

    /// Forgets the page events noted so far: they are of a time a person had the browser.
    pub fn drop_events(&mut self) {
        self.notes.clear();
    }

    /// Takes the page events noted so far, as the `[events]` line shows them.
    pub fn take_events(&mut self) -> Vec<PageEvent> {
        let notes = std::mem::take(&mut self.notes);
        notes
            .into_iter()
            .map(|note| match note {
                Note::Popup(tab) => {
                    let (title, url) = self.tabs.get(&tab).map_or_else(Default::default, |tab| {
                        (tab.title.clone(), tab.url().to_owned())
                    });
                    PageEvent::Popup { tab, title, url }
                }
                Note::TabClosed(tab) => PageEvent::TabClosed { tab },
                Note::Dialog { kind, message } => PageEvent::Dialog { kind, message },
                Note::Download { file } => PageEvent::Download { file },
                Note::FileChooser => PageEvent::FileChooser,
                Note::Blocked { tab, url } => PageEvent::Blocked { tab, url },
            })
            .collect()
    }

    fn note(&mut self, note: Note) {
        if self.notes.len() >= MAX_NOTES {
            self.notes.pop_front();
        }
        self.notes.push_back(note);
        self.noted += 1;
    }

    /// Applies one event. Returns what the dispatcher must do next and whether anything
    /// changed that a waiting call may care about.
    pub fn apply(&mut self, event: &Event) -> (FollowUp, bool) {
        if let Some(mark) = event.mark() {
            if self.marks.len() >= MAX_MARKS {
                self.marks.pop_front();
            }
            self.marks.push_back(mark);
            return (FollowUp::None, true);
        }
        let session = event.session();
        match event.method() {
            "Target.attachedToTarget" => {
                let Some(attached) = parsed::<AttachedToTarget<'_>>(event) else {
                    return (FollowUp::None, false);
                };
                (self.attached(session, &attached), true)
            }
            "Target.detachedFromTarget" => {
                if let Some(detached) = parsed::<DetachedFromTarget<'_>>(event) {
                    self.detached(detached.session_id);
                }
                (FollowUp::None, true)
            }
            "Browser.downloadWillBegin" => {
                if let Some(download) = parsed::<DownloadWillBegin<'_>>(event) {
                    self.download(&download);
                }
                (FollowUp::None, true)
            }
            _ => {
                let Some(tab) = session.and_then(|session| self.tab_of_session(session)) else {
                    return (FollowUp::None, false);
                };
                let changed = self.apply_to_tab(tab, event);
                if let Some(tab) = self.tabs.get_mut(&tab)
                    && let Some(recording) = &tab.recording
                    && !recording.event(tab, event)
                {
                    tab.recording = None;
                }
                match self.to_blank.take() {
                    Some(session) => (FollowUp::Blank(session), true),
                    None => (FollowUp::None, changed),
                }
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one decision per kind of target, each short"
    )]
    fn attached(&mut self, parent: Option<&str>, attached: &AttachedToTarget<'_>) -> FollowUp {
        let info = &attached.target_info;
        let session = SessionId::new(attached.session_id);
        let resume = || {
            if attached.waiting_for_debugger {
                FollowUp::Resume(session.clone())
            } else {
                FollowUp::None
            }
        };
        match (info.kind, parent, info.subtype) {
            // A second session with a tab, such as one the development endpoint opened, is
            // somebody else's.
            ("page", None, None) if self.tab_of_target(info.target_id).is_some() => resume(),
            ("page", None, None) => {
                let id = TabId(self.next_tab);
                self.next_tab += 1;
                let opener = info.opener_id.and_then(|opener| self.tab_of_target(opener));
                let opened_by = opener
                    .and_then(|opener| self.tabs.get(&opener))
                    .map(|opener| opener.origin_of(&opener.main))
                    .filter(|origin| !origin.is_empty());
                // A tab that opens while the browser runs is the driver's own or a page's
                // doing; the tabs a browser starts with are neither.
                let own = self
                    .own_targets
                    .iter()
                    .position(|target| &**target == info.target_id)
                    .map(|at| self.own_targets.swap_remove(at))
                    .is_some();
                let unclaimed = attached.waiting_for_debugger && !own && self.creating > 0;
                let popup = attached.waiting_for_debugger && !own && self.creating == 0;
                let main: Arc<str> = info.target_id.into();
                let doc = self.bump();
                let mut frames = HashMap::new();
                frames.insert(
                    Arc::clone(&main),
                    Frame {
                        parent: None,
                        session: session.clone(),
                        loader: Box::default(),
                        url: info.url.clone().into_owned(),
                        doc,
                        loaded: false,
                        pending: false,
                        world: None,
                        observer: None,
                        owner: None,
                        refused: false,
                    },
                );
                self.tabs.insert(
                    id,
                    Tab {
                        id,
                        target: info.target_id.into(),
                        window: None,
                        session: session.clone(),
                        opener,
                        opened_by,
                        posting: None,
                        posted: false,
                        unclaimed,
                        ready: false,
                        initial_load: None,
                        title: info.title.clone().into_owned(),
                        frames,
                        main,
                        recording: None,
                        simulated_latency_ms: None,
                        reloads: None,
                        page_context: None,
                        requests: HashMap::new(),
                        dialog: None,
                        unreleased: Vec::new(),
                        file_chooser: false,
                        stamp: Stamp::default(),
                        activity: Instant::now(),
                        read_activity: Instant::now(),
                        last_data_request: None,
                        content_updates: 0,
                        native_values: 0,
                        plain_updates: 0,
                        plain_at: Instant::now(),
                        unclassified_at: None,
                        route_started: None,
                        stirs: 0,
                        changes: 0,
                        landed: None,
                        moved: None,
                        failing: None,
                        going_to: String::new(),
                        pending_notices: 0,
                        response_read: ResponseRead::Idle,
                        answered: VecDeque::new(),
                        answer: Answered::default(),
                        blocked: None,
                        capture: None,
                        person_typed: self.native_human,
                        restoring: false,
                        no_pictures: None,
                    },
                );
                self.sessions.insert(attached.session_id.into(), id);
                // A newly opened window belongs to the person when it came from
                // the tab they were directly using. Background and agent popups
                // remain available to inspect without redirecting a running act.
                if self.active.is_none() || (self.native_human && popup && opener == self.active) {
                    self.active = Some(id);
                }
                if attached.waiting_for_debugger {
                    // A tab that opens now opens in front; restored tabs are not known.
                    self.front = Some(id);
                }
                if popup {
                    self.note(Note::Popup(id));
                }
                FollowUp::SetUp {
                    session,
                    waiting: attached.waiting_for_debugger,
                }
            }
            ("iframe", Some(parent), _) => {
                let Some(tab_id) = self.tab_of_session(parent) else {
                    return resume();
                };
                let doc = self.bump();
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return resume();
                };
                let id: Arc<str> = tab
                    .frame_key(info.target_id)
                    .unwrap_or_else(|| info.target_id.into());
                let parent_frame = info
                    .parent_frame_id
                    .and_then(|parent| tab.frame_key(parent))
                    .or_else(|| tab.frames.get(&id).and_then(|frame| frame.parent.clone()));
                let old = tab.frames.insert(
                    Arc::clone(&id),
                    Frame {
                        parent: parent_frame,
                        session: session.clone(),
                        loader: Box::default(),
                        url: info.url.clone().into_owned(),
                        doc,
                        loaded: false,
                        pending: false,
                        world: None,
                        observer: None,
                        owner: None,
                        refused: false,
                    },
                );
                tab.stamp.doc += 1;
                if let Some(old) = old {
                    self.refs.forget_docs(|doc| doc == old.doc);
                }
                self.sessions.insert(attached.session_id.into(), tab_id);
                FollowUp::SetUp {
                    session,
                    waiting: attached.waiting_for_debugger,
                }
            }
            _ => resume(),
        }
    }

    fn detached(&mut self, session: &str) {
        let Some(tab_id) = self.sessions.remove(session) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(&tab_id) else {
            return;
        };
        if tab.session.as_str() == session {
            self.close_tab(tab_id);
            return;
        }
        // An out-of-process frame went away, or moved back into its parent's process; in the
        // second case the parent's session has announced the frame again already.
        let roots: Vec<Arc<str>> = tab
            .frames
            .iter()
            .filter(|(_, frame)| frame.session.as_str() == session)
            .map(|(id, _)| Arc::clone(id))
            .collect();
        let mut gone = Vec::new();
        for id in roots {
            gone.extend(tab.remove_frame(&id));
        }
        tab.stamp.doc += 1;
        self.refs.forget_docs(|doc| gone.contains(&doc));
    }

    fn close_tab(&mut self, id: TabId) {
        let Some(tab) = self.tabs.remove(&id) else {
            return;
        };
        self.sessions.retain(|_, tab| *tab != id);
        let docs: Vec<u64> = tab.frames.values().map(|frame| frame.doc).collect();
        self.refs.forget_docs(|doc| docs.contains(&doc));
        self.cuts.forget_tab(id);
        if self.front == Some(id) {
            self.front = None;
        }
        if self.active == Some(id) {
            self.active = tab
                .opener
                .filter(|opener| self.tabs.contains_key(opener))
                .or_else(|| self.tabs.keys().next_back().copied());
        }
        self.note(Note::TabClosed(id));
    }

    fn download(&mut self, download: &DownloadWillBegin<'_>) {
        self.bump();
        self.note(Note::Download {
            file: download.suggested_filename.clone().into_owned(),
        });
        // The navigation that became a download is over, and no other event says so.
        for tab in self.tabs.values_mut() {
            if let Some(frame) = tab.frames.get_mut(download.frame_id) {
                frame.pending = false;
            }
        }
    }

    /// Applies a frame tree read with `Page.getFrameTree` to the frames no event has described
    /// yet.
    ///
    /// The tree does not say whether a document has loaded, and nothing else does for sure:
    /// Chromium replays a document's lifecycle events when they are turned on, but the replay
    /// has no `load` for a document that never fires one (the first tab's, on Chromium 156).
    /// So `loaded` means here that nothing says the document is loading. A
    /// popup without a later commit also needs an actual load for this loader.
    pub fn apply_frame_tree(&mut self, session: &SessionId, tree: &FrameTree) {
        let Some(tab_id) = self.tab_of_session(session.as_str()) else {
            return;
        };
        let mut pending = vec![tree];
        while let Some(node) = pending.pop() {
            pending.extend(&node.child_frames);
            let doc = self.bump();
            let Some(tab) = self.tabs.get_mut(&tab_id) else {
                return;
            };
            let read = &node.frame;
            if read.id == tab.main.as_ref()
                && (session != &tab.session || read.parent_id.is_some() || read.id != tree.frame.id)
            {
                continue;
            }
            match tab.frames.get_mut(read.id.as_str()) {
                Some(frame) if frame.loader.is_empty() => {
                    frame.loader = read.loader_id.as_str().into();
                    frame.url.clone_from(&read.url);
                    frame.loaded = true;
                }
                Some(_) => {}
                None => {
                    let parent = read
                        .parent_id
                        .as_deref()
                        .and_then(|parent| tab.frame_key(parent));
                    tab.frames.insert(
                        read.id.as_str().into(),
                        Frame {
                            parent,
                            session: session.clone(),
                            loader: read.loader_id.as_str().into(),
                            url: read.url.clone(),
                            doc,
                            loaded: true,
                            pending: false,
                            world: None,
                            observer: None,
                            owner: None,
                            refused: false,
                        },
                    );
                    tab.stamp.doc += 1;
                }
            }
        }
    }

    /// Applies an event of a tab's session or of one of its frames' sessions. Returns whether
    /// a waiting call may care.
    #[expect(clippy::too_many_lines, reason = "one arm per event, each short")]
    fn apply_to_tab(&mut self, tab_id: TabId, event: &Event) -> bool {
        let session = event.session().unwrap_or_default();
        match event.method() {
            "Page.frameAttached" => {
                let Some(attached) = parsed::<FrameAttached<'_>>(event) else {
                    return false;
                };
                let doc = self.bump();
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let parent = tab.frame_key(attached.parent_frame_id);
                let id = tab
                    .frame_key(attached.frame_id)
                    .unwrap_or_else(|| attached.frame_id.into());
                let old = tab.frames.insert(
                    id,
                    Frame {
                        parent,
                        session: SessionId::new(session),
                        loader: Box::default(),
                        url: String::new(),
                        doc,
                        loaded: false,
                        pending: false,
                        world: None,
                        observer: None,
                        owner: None,
                        refused: false,
                    },
                );
                tab.stamp.doc += 1;
                if let Some(old) = old {
                    self.refs.forget_docs(|doc| doc == old.doc);
                }
                true
            }
            "Page.frameDetached" => {
                let Some(detached) = parsed::<FrameDetached<'_>>(event) else {
                    return false;
                };
                // A swap moves the frame to another process; its new session describes it.
                if detached.reason == Some("swap") {
                    return false;
                }
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let gone = tab.remove_frame(detached.frame_id);
                tab.stamp.doc += 1;
                self.refs.forget_docs(|doc| gone.contains(&doc));
                true
            }
            "Page.frameNavigated" => {
                let Some(navigated) = parsed::<FrameNavigated<'_>>(event) else {
                    return false;
                };
                self.committed(tab_id, session, &navigated);
                true
            }
            "Page.navigatedWithinDocument" => {
                let Some(navigated) = parsed::<NavigatedWithinDocument<'_>>(event) else {
                    return false;
                };
                let seq = self.bump();
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let Some(id) = tab.frame_key(navigated.frame_id) else {
                    return false;
                };
                if let Some(frame) = tab.frames.get_mut(&id) {
                    frame.url = navigated.url.clone().into_owned();
                    frame.pending = false;
                }
                if id == tab.main {
                    tab.reloads = None;
                    tab.moved = Some((seq, navigated.url.into_owned()));
                    tab.route_started = Some(Instant::now());
                }
                // A page that takes a new address without a new document (a route of a
                // single-page site) draws what belongs to it next: not quiet yet.
                tab.stir(Instant::now());
                true
            }
            "Page.frameRequestedNavigation" => {
                let Some(requested) = parsed::<FrameRequestedNavigation<'_>>(event) else {
                    return false;
                };
                if requested.disposition != "currentTab" {
                    return false;
                }
                self.asked(tab_id, requested.frame_id, &requested.url)
            }
            "Page.frameStartedNavigating" => {
                let Some(started) = parsed::<FrameStartedNavigating<'_>>(event) else {
                    return false;
                };
                let changed = self.asked(tab_id, started.frame_id, &started.url);
                if let Some(tab) = self.tabs.get_mut(&tab_id)
                    && tab.frame_key(started.frame_id).as_ref() == Some(&tab.main)
                {
                    tab.restoring = matches!(
                        started.navigation_type,
                        "reload"
                            | "reloadBypassingCache"
                            | "historySameDocument"
                            | "historyDifferentDocument"
                    );
                }
                changed
            }
            "Page.frameStoppedLoading" => {
                let Some(stopped) = parsed::<FrameStoppedLoading<'_>>(event) else {
                    return false;
                };
                self.bump();
                self.tabs
                    .get_mut(&tab_id)
                    .is_some_and(|tab| tab.stopped(session, stopped.frame_id))
            }
            "Page.lifecycleEvent" => {
                let Some(lifecycle) = parsed::<LifecycleEvent<'_>>(event) else {
                    return false;
                };
                matches!(lifecycle.name, "load" | "DOMContentLoaded")
                    && self
                        .tabs
                        .get_mut(&tab_id)
                        .is_some_and(|tab| tab.lifecycle(session, &lifecycle))
            }
            "Page.javascriptDialogOpening" => {
                let Some(opening) = parsed::<JavascriptDialogOpening<'_>>(event) else {
                    return false;
                };
                let kind = match opening.kind {
                    "confirm" => DialogKind::Confirm,
                    "prompt" => DialogKind::Prompt,
                    "beforeunload" => DialogKind::Beforeunload,
                    _ => DialogKind::Alert,
                };
                let message = opening.message.into_owned();
                let opened = self.bump();
                let by_step = self.acting.clone();
                let raised_in = event
                    .params::<OpenedIn<'_>>()
                    .ok()
                    .and_then(|opened| opened.frame_id);
                if let Some(tab) = self.tabs.get_mut(&tab_id) {
                    // Without the frame's id, the root frame of the session that announced
                    // it: the dialog came from that process.
                    let frame = raised_in
                        .and_then(|frame| tab.frame_key(&frame))
                        .or_else(|| tab.root_of_session(session));
                    tab.dialog = Some(Dialog {
                        open: OpenDialog {
                            kind,
                            message: message.clone(),
                        },
                        session: SessionId::new(session),
                        opened,
                        frame,
                        opener: by_step,
                    });
                }
                self.note(Note::Dialog { kind, message });
                true
            }
            "Page.javascriptDialogClosed" => {
                let Some(closed) = parsed::<JavascriptDialogClosed>(event) else {
                    return false;
                };
                self.bump();
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let dialog = tab.dialog.take();
                if !tab.unreleased.is_empty() {
                    let releases = std::mem::take(&mut tab.unreleased);
                    self.to_release = Some((tab.session.clone(), releases));
                }
                // "Stay on this page": the navigation that asked is over, and no other event
                // says so.
                let stays = !closed.result
                    && dialog.is_some_and(|dialog| dialog.open.kind == DialogKind::Beforeunload);
                if stays {
                    for frame in tab.frames.values_mut() {
                        frame.pending = false;
                    }
                }
                true
            }
            "Page.fileChooserOpened" => {
                if parsed::<FileChooserOpened>(event).is_some()
                    && let Some(tab) = self.tabs.get_mut(&tab_id)
                {
                    tab.file_chooser = true;
                    self.note(Note::FileChooser);
                }
                true
            }
            "Network.requestWillBeSent" => {
                let Some(request) = parsed::<RequestWillBeSent<'_>>(event) else {
                    return false;
                };
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let now = Instant::now();
                tab.stir(now);
                let data = matches!(request.kind, Some("Fetch" | "XHR"));
                if data {
                    tab.last_data_request = Some(now);
                }
                if tab.requests.len() >= MAX_REQUESTS {
                    tab.requests
                        .retain(|_, request| request.at + STREAM_AFTER > now);
                }
                // A navigation that sends a form: the document it loads is one that a
                // reload would send the form for again. A redirect asks anew under the same
                // id, with the method the browser goes on with.
                if request.kind == Some("Document") && request.request_id == request.loader_id {
                    let posts = event
                        .params::<Sent<'_>>()
                        .is_ok_and(|sent| sent.request.method.eq_ignore_ascii_case("POST"));
                    if posts {
                        tab.posting = Some(request.loader_id.into());
                    } else if tab.posting.as_deref() == Some(request.loader_id) {
                        tab.posting = None;
                    }
                }
                if tab.requests.len() < MAX_REQUESTS {
                    let kind = request.kind.unwrap_or_default();
                    let frame = request.frame_id.and_then(|frame| tab.frame_key(frame));
                    tab.requests.insert(
                        request.request_id.into(),
                        Request {
                            at: now,
                            frame,
                            loader: request.loader_id.into(),
                            data,
                            document: kind == "Document" && request.request_id == request.loader_id,
                            layout: matches!(kind, "Stylesheet" | "Image" | "Font" | "Media"),
                        },
                    );
                }
                false
            }
            "Network.responseReceived" => {
                let Some(received) = parsed::<ResponseReceived<'_>>(event) else {
                    return false;
                };
                if received.kind != "Document" {
                    return false;
                }
                let answered = event
                    .params::<Got<'_>>()
                    .map_or_else(|_| Answered::default(), |got| got.answered());
                if let Some(tab) = self.tabs.get_mut(&tab_id) {
                    if tab.answered.len() >= MAX_ANSWERED {
                        tab.answered.pop_front();
                    }
                    tab.answered.push_back(DocumentAnswer {
                        loader: received.loader_id.into(),
                        server: received.response.remote_ip_address.map(Into::into),
                        answered,
                    });
                }
                false
            }
            "Network.loadingFinished" => {
                let Some(finished) = parsed::<LoadingFinished<'_>>(event) else {
                    return false;
                };
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                if let Some(request) = tab.requests.remove(finished.request_id) {
                    if request.document {
                        tab.response_ended(session, &request, false);
                    }
                    tab.stir(Instant::now());
                    if request.layout {
                        tab.stamp.layout += 1;
                    }
                }
                true
            }
            "Network.loadingFailed" => {
                let Some(failed) = parsed::<LoadingFailed<'_>>(event) else {
                    return false;
                };
                self.bump();
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let Some(request) = tab.requests.remove(failed.request_id) else {
                    return true;
                };
                if request.document {
                    tab.response_ended(session, &request, true);
                }
                tab.stir(Instant::now());
                if let (true, Some(frame)) = (request.document, request.frame) {
                    // An aborted navigation commits nothing; any other failure is followed by
                    // Chromium's error page. Only the top frame's failure is the tab's: an
                    // error page inside a frame is a document like any other there.
                    if failed.canceled || failed.error_text == "net::ERR_ABORTED" {
                        if let Some(state) = tab.frames.get_mut(&frame) {
                            state.pending = false;
                        }
                    } else if frame == tab.main {
                        tab.failing = Some(failed.error_text.to_owned());
                    }
                }
                true
            }
            "Runtime.bindingCalled" => {
                let Some(called) = parsed::<BindingCalled<'_>>(event) else {
                    return false;
                };
                if called.name != BINDING {
                    return false;
                }
                let title = called.payload.strip_prefix("title:");
                if title.is_some() || matches!(called.payload.as_ref(), "focused" | "visible") {
                    // Only the isolated world of the top frame speaks for this tab.
                    let active_window = self.active.and_then(|id| self.tabs.get(&id)?.window);
                    let Some(tab) = self.tabs.get_mut(&tab_id) else {
                        return false;
                    };
                    // A same-origin popup can keep its initial isolated context
                    // across the first commit. Its readiness observer is reset on
                    // commit, but Chromium does not announce a new context for it.
                    let context = tab.main_frame().and_then(|frame| match frame.observer {
                        Some(observer) => Some(observer.context),
                        None if title.is_some() && tab.opener.is_some() => frame.world,
                        None => None,
                    });
                    if tab.session.as_str() != session
                        || context.is_none()
                        || context != called.execution_context_id
                    {
                        return false;
                    }
                    if let Some(title) = title {
                        tab.stamp.title += 1;
                        title.clone_into(&mut tab.title);
                        return false;
                    }
                    let selected = called.payload == "focused"
                        || tab.window.is_some() && tab.window == active_window;
                    if selected {
                        self.active = Some(tab_id);
                        self.front = Some(tab_id);
                    }
                    return selected;
                }
                // `bits,age`: what changed, and how many milliseconds before the report. The
                // script holds a report back while the page keeps changing; the wait for quiet
                // counts from the change, not from the report.
                let mut parts = called.payload.split(',');
                let bits = parts
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(REPORT_DOM);
                let age =
                    Duration::from_millis(parts.next().and_then(|n| n.parse().ok()).unwrap_or(0))
                        .min(REPORT_HOLD);
                let region_remaining = parts
                    .next()
                    .and_then(|n| n.parse().ok())
                    .map(Duration::from_millis);
                let Some(tab) = self.tabs.get_mut(&tab_id) else {
                    return false;
                };
                let now = Instant::now();
                let at = now.checked_sub(age).unwrap_or(now);
                // Keep the original activity signal and the capture stamps independent
                // of how a visible result is recognized.
                tab.feedback(at);
                if bits & (REPORT_DOM | REPORT_SCROLL) != 0 {
                    tab.changes += 1;
                }
                tab.observer_readiness(
                    bits,
                    at,
                    session,
                    called.execution_context_id,
                    region_remaining,
                );
                // A focus that moved reads differently in the outline too.
                if bits & (REPORT_DOM | REPORT_FEEDBACK) != 0 {
                    tab.stamp.dom += 1;
                }
                if bits & REPORT_SCROLL != 0 {
                    tab.stamp.scroll += 1;
                }
                true
            }
            "Runtime.executionContextCreated" => {
                let Some(created) = parsed::<ExecutionContextCreated<'_>>(event) else {
                    return false;
                };
                let context = created.context;
                if let Some(tab) = self.tabs.get_mut(&tab_id)
                    && tab.session.as_str() == session
                    && context
                        .aux_data
                        .as_ref()
                        .is_some_and(|aux| aux.is_default && aux.frame_id == Some(&*tab.main))
                {
                    tab.page_context = Some(context.id);
                }
                if context.name != crate::dispatch::WORLD {
                    return false;
                }
                let frame = context.aux_data.and_then(|aux| aux.frame_id);
                if let Some(tab) = self.tabs.get_mut(&tab_id)
                    && let Some(frame) = frame.and_then(|frame| tab.frames.get_mut(frame))
                    && frame.session.as_str() == session
                {
                    if frame
                        .observer
                        .is_none_or(|observer| observer.context != context.id)
                    {
                        frame.observer = Some(DocumentObserver {
                            context: context.id,
                            loading: false,
                            checking: false,
                            static_page: false,
                            large_at: None,
                            disabled_since: None,
                            last_content: None,
                            region_message: None,
                        });
                    }
                    frame.world = Some(context.id);
                }
                false
            }
            "Runtime.executionContextDestroyed" => {
                let Some(destroyed) = parsed::<ExecutionContextDestroyed>(event) else {
                    return false;
                };
                if let Some(tab) = self.tabs.get_mut(&tab_id) {
                    for frame in tab.frames.values_mut() {
                        if frame.session.as_str() == session {
                            if tab.session.as_str() == session
                                && tab.page_context == Some(destroyed.execution_context_id)
                            {
                                tab.page_context = None;
                            }
                            if frame.world == Some(destroyed.execution_context_id) {
                                frame.world = None;
                            }
                            if frame.observer.is_some_and(|observer| {
                                observer.context == destroyed.execution_context_id
                            }) {
                                frame.observer = None;
                            }
                        }
                    }
                }
                false
            }
            "Runtime.executionContextsCleared" => {
                if let Some(tab) = self.tabs.get_mut(&tab_id) {
                    if tab.session.as_str() == session {
                        tab.page_context = None;
                    }
                    for frame in tab.frames.values_mut() {
                        if frame.session.as_str() == session {
                            frame.world = None;
                            frame.observer = None;
                        }
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// A frame was asked to go to `url`, by the page or by the browser.
    fn asked(&mut self, tab_id: TabId, frame: &str, url: &str) -> bool {
        self.bump();
        let Some(tab) = self.tabs.get_mut(&tab_id) else {
            return false;
        };
        let Some(id) = tab.frame_key(frame) else {
            return false;
        };
        if let Some(frame) = tab.frames.get_mut(&id) {
            if id == tab.main
                && !frame.pending
                && matches!(tab.response_read, ResponseRead::Waiting)
            {
                tab.response_read = ResponseRead::Idle;
            }
            frame.pending = true;
        }
        if id == tab.main {
            url.clone_into(&mut tab.going_to);
            tab.pending_notices = 0;
        }
        true
    }

    fn committed(&mut self, tab_id: TabId, session: &str, navigated: &FrameNavigated<'_>) {
        let read = &navigated.frame;
        let seq = self.bump();
        let Some(tab) = self.tabs.get_mut(&tab_id) else {
            return;
        };
        let id: Arc<str> = tab.frame_key(read.id).unwrap_or_else(|| read.id.into());
        let mut blocked_url = None;
        let mut url = read.url.clone().into_owned();
        if let Some(fragment) = &read.url_fragment {
            url.push_str(fragment);
        }
        let is_main = id == tab.main;
        // The same document announced twice: by an event and by the frame tree read at setup.
        if let Some(frame) = tab.frames.get_mut(&id)
            && &*frame.loader == read.loader_id
        {
            frame.url = url;
            return;
        }
        let mut gone = tab.remove_children(&id);
        let known = tab.frames.get(&id);
        let parent = read
            .parent_id
            .and_then(|parent| tab.frame_key(parent))
            .or_else(|| known.and_then(|frame| frame.parent.clone()));
        // The new document's world may have been announced before the document itself; a world
        // of the old document is forgotten when the browser says it is gone, and a stale id
        // only costs the call that uses it one more round trip.
        let world = known
            .filter(|frame| frame.session.as_str() == session)
            .and_then(|frame| frame.world);
        let owner = known.and_then(|frame| frame.owner);
        // Where the document is, by its address and by the server that answered.
        let answer = tab
            .answered
            .iter()
            .position(|answer| *answer.loader == *read.loader_id)
            .and_then(|at| tab.answered.remove(at));
        let server = answer.as_ref().and_then(|answer| answer.server.as_deref());
        let refused = self.intranet.refused(&url, server, self.allow_loopback);
        let from = if is_main { tab.location_id() } else { 0 };
        let old = tab.frames.insert(
            Arc::clone(&id),
            Frame {
                parent,
                session: SessionId::new(session),
                loader: read.loader_id.into(),
                url: url.clone(),
                doc: seq,
                // A document that comes back from the back/forward cache loaded long ago.
                loaded: navigated.kind == Some("BackForwardCacheRestore"),
                pending: false,
                world,
                observer: None,
                owner,
                refused: refused.is_some(),
            },
        );
        if let Some(old) = old {
            gone.push(old.doc);
        }
        tab.requests.retain(|_, request| {
            request.frame.as_ref() != Some(&id) || &*request.loader == read.loader_id
        });
        tab.stamp.doc += 1;
        tab.stir(Instant::now());
        if is_main {
            tab.reset_main_document();
            // A page the browser shows again comes with what its fields held.
            let restored = navigated.kind == Some("BackForwardCacheRestore")
                || std::mem::take(&mut tab.restoring);
            if !restored {
                tab.person_typed = self.native_human;
            }
            tab.posted = tab.posting.take().as_deref() == Some(read.loader_id);
            tab.answer = answer.map_or_else(Answered::default, |answer| answer.answered);
            let reason = tab.failing.take();
            let failed = read
                .unreachable_url
                .as_ref()
                .map(|_| reason.unwrap_or_else(|| "the page could not be loaded".to_owned()));
            let url = read
                .unreachable_url
                .as_ref()
                .map_or(url, |unreachable| unreachable.clone().into_owned());
            if tab.judge(seq, &url, refused) {
                self.to_blank = Some(tab.session.clone());
                blocked_url = Some(url.clone());
            }
            tab.response_committed(session, failed.is_some());
            tab.landed = Some(Landed {
                seq,
                from,
                url,
                failed,
            });
            tab.moved = None;
        }
        self.refs.forget_docs(|doc| gone.contains(&doc));
        if let Some(url) = blocked_url {
            self.note(Note::Blocked { tab: tab_id, url });
        }
    }
}

/// The parameters of an event, or `None` (with a log line) when they cannot be read.
fn parsed<'a, E: nb_cdp::protocol::EventParams<'a>>(event: &'a Event) -> Option<E> {
    match event.params::<E>() {
        Ok(params) => Some(params),
        Err(error) => {
            tracing::warn!(method = event.method(), %error, "cannot read an event");
            None
        }
    }
}
