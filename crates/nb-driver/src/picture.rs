//! Pictures of what a tab shows: for the trace as an `act` begins and ends, and for whoever
//! asks to see the screen.
//!
//! A picture's command goes onto the pipe at the moment it is asked for, and its answer is
//! waited for in a task of its own. The browser makes the picture a moment later, of the page
//! as it is by then, and goes on with the commands behind it meanwhile (seen on Chromium 156:
//! a picture asked for ahead of a `fill` showed the filled field). So the picture as a call
//! ends costs the call nothing: nothing follows it, and the daemon picks it up after the
//! call's response has left. The picture as a call begins is the one the call before left,
//! when the screen is still as that call left it, even if the picture is still on its way.
//! The first step waits at most [`BEFORE_WAIT`] for its picture, including a retry if the
//! previous picture failed. A late picture is not used as the new call's starting screen.
//!
//! No picture is taken of a tab a person typed into until it has loaded a new page, of a
//! page the policy keeps out of the trace (a payment window, a bank), of a tab that is not
//! in front (the browser does not draw it), or while a person has the browser. The trace
//! says which ([`PictureSkipped`]).

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use nb_api::control::PictureSkipped;
use nb_api::{ApiError, ErrorCode, TabId};
use nb_cdp::protocol::page::CaptureScreenshot;
use nb_cdp::{Cdp, SessionId};
use tokio::sync::watch;
use tokio::time::{Instant, timeout_at};

use crate::Inner;
use crate::model::{LeftScreen, State};
use crate::snapshot::tab_gone;

/// How long a picture may take. A tab that is not drawn (hidden behind another, or on its way
/// to a page) may never answer.
const PICTURE_WAIT: Duration = Duration::from_secs(5);

/// How the pictures of the trace are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pictures {
    /// The JPEG quality, 1 to 100.
    pub quality: u8,
}

/// How long the first step of an `act` waits for the picture of the screen before it. A
/// picture takes about 45 ms (measured in the development container); a tab that is not drawn
/// gives none, and its call goes on without one after this long.
pub(crate) const BEFORE_WAIT: Duration = Duration::from_millis(150);

/// A picture that is being taken, or has been. Clones are the same picture: the screen as
/// one `act` left it is the screen as the next found it.
#[derive(Debug, Clone)]
pub struct Picture {
    taken: watch::Receiver<Taking>,
}

#[derive(Debug, Clone)]
enum Taking {
    Asked,
    There(Option<Arc<str>>),
}

impl Picture {
    fn there(picture: Option<String>) -> Self {
        let (_, taken) = watch::channel(Taking::There(picture.map(Arc::from)));
        Self { taken }
    }

    /// The picture as a JPEG in base64, once the browser has made it. `None` when it could
    /// not be taken.
    pub async fn jpeg_base64(mut self) -> Option<Arc<str>> {
        let there = self
            .taken
            .wait_for(|taking| matches!(taking, Taking::There(_)))
            .await;
        match there.as_deref() {
            Ok(Taking::There(picture)) => picture.clone(),
            // The wait for it was given up.
            Ok(Taking::Asked) | Err(_) => None,
        }
    }
}

/// What an `act` leaves for the trace beside its result.
#[derive(Debug, Default)]
pub struct Traced {
    /// The address of the call's tab when it got its turn; empty when it began with no tab
    /// open or never got its turn.
    pub url_before: String,
    /// The address of the tab the call ended on.
    pub url_after: String,
    /// The screen as the call began.
    pub before: Option<Picture>,
    /// The screen as the call ended.
    pub after: Option<Picture>,
    /// Why there is no picture of the screen as the call began, when one was left out.
    pub before_skipped: Option<PictureSkipped>,
    pub after_skipped: Option<PictureSkipped>,
}

/// Sends the command for a picture of the tab behind `session` now and returns at once.
pub(crate) fn take(cdp: &Cdp, session: SessionId, pictures: Pictures) -> Picture {
    let cdp = cdp.clone();
    let mut asked = Box::pin(async move {
        let shot = capture(pictures.quality);
        let answer = tokio::time::timeout(PICTURE_WAIT, cdp.call(Some(&session), &shot)).await;
        match answer {
            Ok(Ok(shot)) => Some(shot.data),
            Ok(Err(error)) => {
                tracing::debug!(%error, "a picture for the trace could not be taken");
                None
            }
            Err(_) => {
                tracing::debug!("a picture for the trace was not there in time");
                None
            }
        }
    });
    // Polled once here: that is what puts the command on the pipe, before anything the
    // caller sends after this returns. The answer cannot be there yet.
    let mut context = Context::from_waker(Waker::noop());
    if let Poll::Ready(done) = asked.as_mut().poll(&mut context) {
        return Picture::there(done);
    }
    let (made, taken) = watch::channel(Taking::Asked);
    tokio::spawn(async move {
        // Dropping a before picture cancels the CDP request only when the previous
        // call's trace has also stopped waiting for the same picture.
        tokio::select! {
            () = made.closed() => {}
            picture = asked => {
                let _ = made.send(Taking::There(picture.map(Arc::from)));
            }
        }
    });
    Picture { taken }
}

/// A picture of a tab for the trace, or why there is none.
pub(crate) type Shot = Result<Picture, Option<PictureSkipped>>;

impl Inner {
    /// Why no picture of `tab` is kept for the trace now, if none is. `Err(None)` when no
    /// pictures are taken at all or the tab is gone.
    fn pictures_of(
        &self,
        state: &mut State,
        tab: TabId,
    ) -> Result<Pictures, Option<PictureSkipped>> {
        let pictures = self.options.pictures.ok_or(None)?;
        let front = state.front;
        let tab = state.tabs.get_mut(&tab).ok_or(None)?;
        if tab.person_typed {
            return Err(Some(PictureSkipped::AfterPerson));
        }
        // Asked once for the documents the tab holds, not at every picture.
        let kept_out = match tab.no_pictures {
            Some((doc, kept_out)) if doc == tab.stamp.doc => kept_out,
            _ => {
                let kept_out = tab
                    .frames
                    .values()
                    .any(|frame| self.policy.no_pictures_of(&frame.url));
                tab.no_pictures = Some((tab.stamp.doc, kept_out));
                kept_out
            }
        };
        if kept_out {
            return Err(Some(PictureSkipped::StrictOrigin));
        }
        if front != Some(tab.id) {
            return Err(Some(PictureSkipped::NotInFront));
        }
        Ok(pictures)
    }

    /// The address `tab` shows and a picture of it as a call leaves it, whose command is on
    /// its way to the browser when this returns. The picture is kept for the call that
    /// comes next.
    pub(crate) fn picture_after(&self, cdp: &Cdp, tab: Option<TabId>) -> (String, Shot) {
        let mut state = self.lock();
        state.left = None;
        let Some(id) = tab.filter(|tab| state.tabs.contains_key(tab)) else {
            return (String::new(), Err(None));
        };
        let allowed = self.pictures_of(&mut state, id);
        let Some(tab) = state.tabs.get(&id) else {
            return (String::new(), Err(None));
        };
        let url = tab.url().to_owned();
        let shot = allowed.map(|pictures| take(cdp, tab.session.clone(), pictures));
        if let Ok(picture) = &shot {
            state.left = Some(LeftScreen {
                tab: id,
                stamp: tab.stamp,
                picture: picture.clone(),
            });
        }
        (url, shot)
    }

    /// The address `tab` shows and the screen as a call finds it: the picture the call
    /// before left when nothing has changed since, else one taken now. The first step waits
    /// until the browser has made it, or it would show what the step did; one that is not
    /// there within [`BEFORE_WAIT`] is given up.
    pub(crate) async fn picture_before(&self, cdp: &Cdp, tab: Option<TabId>) -> (String, Shot) {
        let deadline = Instant::now() + BEFORE_WAIT;
        loop {
            let (url, picture, reused) = {
                let mut state = self.lock();
                let Some(id) = tab.filter(|tab| state.tabs.contains_key(tab)) else {
                    return (String::new(), Err(None));
                };
                let allowed = self.pictures_of(&mut state, id);
                let left = state.left.take();
                let Some(tab) = state.tabs.get(&id) else {
                    return (String::new(), Err(None));
                };
                let url = tab.url().to_owned();
                let pictures = match allowed {
                    Ok(pictures) => pictures,
                    Err(why) => return (url, Err(why)),
                };
                match left {
                    Some(left) if left.tab == id && left.stamp == tab.stamp => {
                        (url, left.picture, true)
                    }
                    _ => (url, take(cdp, tab.session.clone(), pictures), false),
                }
            };
            match timeout_at(deadline, picture.clone().jpeg_base64()).await {
                Ok(Some(_)) => return (url, Ok(picture)),
                // The previous picture was consumed above. Check the policy and tab
                // again before taking one fresh picture within the original deadline.
                Ok(None) if reused && Instant::now() < deadline => {}
                _ => return (url, Err(Some(PictureSkipped::NotTaken))),
            }
        }
    }
}

fn capture(quality: u8) -> CaptureScreenshot {
    CaptureScreenshot {
        format: "jpeg",
        quality: quality.clamp(1, 100),
        optimize_for_speed: true,
    }
}

impl Inner {
    /// A picture of `tab`, or of the active tab, for whoever may see the screen. It takes no
    /// turn: a picture changes nothing, and a call that runs is not held up by it.
    pub(crate) async fn screenshot(
        &self,
        tab: Option<TabId>,
        quality: u8,
    ) -> Result<String, ApiError> {
        let (cdp, tab, session) = {
            let state = self.lock();
            let cdp = state.cdp.clone().ok_or_else(|| {
                ApiError::new(ErrorCode::BrowserRestarted, "the browser is not running")
            })?;
            let tab = state.pick_tab(tab)?;
            let session = state
                .tabs
                .get(&tab)
                .map(|tab| tab.session.clone())
                .ok_or_else(|| tab_gone(tab))?;
            (cdp, tab, session)
        };
        let shot = capture(quality);
        let call = pin!(cdp.call(Some(&session), &shot));
        match tokio::time::timeout(PICTURE_WAIT, call).await {
            Ok(Ok(shot)) => Ok(shot.data),
            Ok(Err(error)) => Err(crate::cdp_error(error)),
            Err(_) => Err(ApiError::new(
                ErrorCode::Timeout,
                format!(
                    "tab {tab} gave no picture within {} s; a tab that is not shown is not drawn",
                    PICTURE_WAIT.as_secs()
                ),
            )),
        }
    }
}

/// The last screen stays local to a driver, with no image bytes retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Screen {
    pub id: nb_api::SnapshotId,
    tab: TabId,
    generation: u64,
    pub stamp: crate::model::Stamp,
    digest: [u8; 32],
}

pub(crate) fn changed() -> ApiError {
    ApiError::new(
        ErrorCode::PageChanged,
        "the active tab requires a new visual snapshot",
    )
}

impl Inner {
    fn visual_state(&self, tab: TabId, id: nb_api::SnapshotId) -> Result<Screen, ApiError> {
        self.visual_state_locked(&self.lock(), tab, id)
    }

    pub(crate) fn visual_state_locked(
        &self,
        state: &State,
        tab: TabId,
        id: nb_api::SnapshotId,
    ) -> Result<Screen, ApiError> {
        let page = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
        if state.front != Some(tab)
            || state.active != Some(tab)
            || page.person_typed
            || page.dialog.is_some()
            || page.waiting_for().is_some()
            || page
                .frames
                .values()
                .any(|frame| self.policy.no_pictures_of(&frame.url))
        {
            return Err(ApiError::new(
                ErrorCode::DeniedByPolicy,
                "this tab cannot be captured for an agent",
            ));
        }
        Ok(Screen {
            id,
            tab,
            generation: state.generation,
            stamp: page.stamp,
            digest: [0; 32],
        })
    }

    pub(crate) async fn visual(
        &self,
        tab: TabId,
        id: nb_api::SnapshotId,
    ) -> Result<(Screen, String, String), ApiError> {
        use nb_cdp::protocol::page::GetLayoutMetrics;
        use sha2::{Digest, Sha256};
        let mut screen = self.visual_state(tab, id)?;
        let (cdp, session) = {
            let state = self.lock();
            let page = state.tabs.get(&tab).ok_or_else(changed)?;
            (state.cdp.clone().ok_or_else(changed)?, page.session.clone())
        };
        let view =
            tokio::time::timeout(PICTURE_WAIT, cdp.call(Some(&session), &GetLayoutMetrics {}))
                .await
                .map_err(|_| changed())?
                .map_err(crate::cdp_error)?
                .css_layout_viewport;
        let bytes = self.screenshot(Some(tab), 82).await?;
        if screen != self.visual_state(tab, id)? {
            return Err(changed());
        }
        let info = format!(
            "[visual] {id} viewport {}x{} CSS pixels, origin top left",
            view.client_width, view.client_height
        );
        let mut digest = Sha256::new();
        digest.update(info.as_bytes());
        digest.update(view.page_x.to_le_bytes());
        digest.update(view.page_y.to_le_bytes());
        digest.update(bytes.as_bytes());
        screen.digest = digest.finalize().into();
        Ok((screen, bytes, info))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;
    use crate::testkit::{Recorded, settle};
    use nb_cdp::fake::{Answer, Request};
    use serde_json::json;

    const CAPTURE: &str = "Page.captureScreenshot";

    async fn page() -> (Recorded, Cdp, Option<TabId>) {
        let recorded = Recorded::open_with(
            "form-post",
            Options {
                pictures: Some(Pictures { quality: 50 }),
                ..Options::default()
            },
        )
        .await;
        settle().await;
        let mut state = recorded.driver.inner.lock();
        let cdp = state.cdp.clone().unwrap();
        let tab = state.active;
        state.front = tab;
        drop(state);
        (recorded, cdp, tab)
    }

    #[tokio::test(start_paused = true)]
    async fn consecutive_calls_share_a_picture_still_on_the_pipe() {
        let (recorded, cdp, tab) = page().await;
        recorded
            .browser
            .answer(CAPTURE, Answer::Result(json!({"data": "shared"})));
        let inner = &recorded.driver.inner;
        let after = inner.picture_after(&cdp, tab).1.unwrap();
        // No yield since the request: the fake browser has yet to answer it.
        let before = inner.picture_before(&cdp, tab).await.1.unwrap();
        assert_eq!(before.jpeg_base64().await, after.jpeg_base64().await);
        assert_eq!(recorded.sent(CAPTURE), 1);
    }

    // Change the browser state while a screenshot is in flight, before
    // the old frame reaches the driver. Each reply identifies its attempt.
    async fn visual_page(
        mut change: impl FnMut(&mut crate::model::State, TabId, usize) + Send + 'static,
    ) -> Recorded {
        let (recorded, _, tab) = page().await;
        recorded.browser.answer(
            "Page.getLayoutMetrics",
            Answer::Result(json!({"cssLayoutViewport":{
                "pageX":0,"pageY":0,"clientWidth":1280,"clientHeight":713
            }})),
        );
        let inner = Arc::downgrade(&recorded.driver.inner);
        let mut count = 0;
        recorded.browser.respond(CAPTURE, move |_: &Request| {
            count += 1;
            change(&mut inner.upgrade().unwrap().lock(), tab.unwrap(), count);
            (
                Vec::new(),
                Answer::Result(json!({"data":format!("picture-{count}")})),
            )
        });
        recorded
    }

    fn visual_args() -> nb_api::tools::SnapshotArgs {
        nb_api::tools::SnapshotArgs {
            visual: true,
            ..Default::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn visual_read_publishes_only_the_final_stable_frame() {
        let recorded = visual_page(|state, tab, attempt| {
            if attempt == 1 {
                state.tabs.get_mut(&tab).unwrap().stamp.dom += 1;
            }
        })
        .await;
        let before = recorded.driver.counters();
        let result = recorded
            .driver
            .snapshot(&visual_args(), &crate::Cancel::new())
            .await;
        assert!(result.ok, "{}", result.text);
        assert_eq!(
            result.attachment,
            Some(nb_api::tools::Attachment::Image {
                base64: "picture-2".into()
            })
        );
        let published = result.data.unwrap().view.snapshot_id;
        assert_eq!(published.0, before.next_snapshot);
        assert_eq!(
            recorded.driver.counters().next_snapshot,
            before.next_snapshot + 1
        );
        assert_eq!(recorded.sent(CAPTURE), 2);
        assert_eq!(recorded.sent("Accessibility.getFullAXTree"), 2);
        assert_eq!(
            recorded.driver.inner.lock().visual.as_ref().unwrap().id,
            published
        );
    }

    #[tokio::test(start_paused = true)]
    async fn visual_read_never_retries_input_navigation_or_authority_changes() {
        for (case, expected) in [
            ("continuous", 2),
            ("input", 1),
            ("document", 1),
            ("reconnect", 1),
            ("person", 1),
            ("inactive", 1),
            ("popup", 1),
        ] {
            let recorded = visual_page(move |state, tab, _| {
                let page = state.tabs.get_mut(&tab).unwrap();
                page.stamp.dom += 1;
                match case {
                    "continuous" => (),
                    "input" => page.stamp.input += 1,
                    "document" => page.stamp.doc += 1,
                    "reconnect" => state.generation += 1,
                    "person" => page.person_typed = true,
                    "inactive" => state.active = None,
                    "popup" => state.noted += 1,
                    _ => unreachable!(),
                }
            })
            .await;
            let before = recorded.driver.counters();
            let result = recorded
                .driver
                .snapshot(&visual_args(), &crate::Cancel::new())
                .await;
            assert!(!result.ok && result.attachment.is_none(), "{case}");
            let code = result.error.unwrap().code;
            assert_eq!(
                code,
                if matches!(case, "person" | "inactive") {
                    ErrorCode::DeniedByPolicy
                } else {
                    ErrorCode::PageChanged
                },
                "{case}"
            );
            assert_eq!(recorded.sent(CAPTURE), expected, "{case}");
            assert_eq!(
                recorded.driver.counters().next_snapshot,
                before.next_snapshot,
                "{case}"
            );
            assert_eq!(
                recorded.driver.counters().next_ref,
                before.next_ref,
                "{case}"
            );
            assert!(recorded.driver.inner.lock().visual.is_none(), "{case}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_changed_page_does_not_share_a_pending_picture() {
        let (recorded, cdp, tab) = page().await;
        let mut count = 0;
        recorded.browser.respond(CAPTURE, move |_: &Request| {
            count += 1;
            (
                Vec::new(),
                Answer::Result(json!({"data": format!("shot{count}")})),
            )
        });
        let inner = &recorded.driver.inner;
        let after = inner.picture_after(&cdp, tab).1.unwrap();
        inner.lock().tabs.get_mut(&tab.unwrap()).unwrap().stamp.dom += 1;
        let before = inner.picture_before(&cdp, tab).await.1.unwrap();
        assert_eq!(before.jpeg_base64().await.as_deref(), Some("shot2"));
        assert_eq!(after.jpeg_base64().await.as_deref(), Some("shot1"));
    }

    #[tokio::test(start_paused = true)]
    async fn the_before_timeout_does_not_cancel_the_previous_trace() {
        let (recorded, cdp, tab) = page().await;
        recorded.browser.answer(CAPTURE, Answer::Silent);
        let inner = &recorded.driver.inner;
        let began = Instant::now();
        let after = inner.picture_after(&cdp, tab).1.unwrap();
        assert_eq!(
            inner.picture_before(&cdp, tab).await.1.unwrap_err(),
            Some(PictureSkipped::NotTaken)
        );
        assert_eq!(began.elapsed(), BEFORE_WAIT);
        assert!(after.jpeg_base64().await.is_none());
        assert_eq!(began.elapsed(), PICTURE_WAIT);
        assert_eq!(recorded.sent(CAPTURE), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_uses_only_the_time_left_for_the_before_picture() {
        let (recorded, cdp, tab) = page().await;
        recorded.browser.answer(CAPTURE, Answer::Silent);
        let inner = &recorded.driver.inner;
        let began = Instant::now();
        let (made, taken) = watch::channel(Taking::Asked);
        let id = tab.unwrap();
        let stamp = inner.lock().tabs[&id].stamp;
        inner.lock().left = Some(LeftScreen {
            tab: id,
            stamp,
            picture: Picture { taken },
        });
        tokio::spawn(async move {
            tokio::time::sleep(BEFORE_WAIT / 2).await;
            made.send(Taking::There(None)).unwrap();
        });
        assert_eq!(
            inner.picture_before(&cdp, tab).await.1.unwrap_err(),
            Some(PictureSkipped::NotTaken)
        );
        assert_eq!(began.elapsed(), BEFORE_WAIT);
        assert_eq!(recorded.sent(CAPTURE), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_previous_picture_is_retried_once() {
        for completed in [false, true] {
            let (recorded, cdp, tab) = page().await;
            let mut first = true;
            recorded.browser.respond(CAPTURE, move |_: &Request| {
                let answer = if std::mem::take(&mut first) {
                    Answer::Error {
                        code: -32000,
                        message: "failed".to_owned(),
                    }
                } else {
                    Answer::Result(json!({"data": "retry"}))
                };
                (Vec::new(), answer)
            });
            let inner = &recorded.driver.inner;
            let after = inner.picture_after(&cdp, tab).1.unwrap();
            if completed {
                assert!(after.jpeg_base64().await.is_none());
            }
            let before = inner.picture_before(&cdp, tab).await.1.unwrap();
            assert_eq!(before.jpeg_base64().await.as_deref(), Some("retry"));
            assert_eq!(recorded.sent(CAPTURE), 2);
        }
    }
}
