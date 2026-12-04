//! Pictures of what a tab shows: for the trace as an `act` begins and ends, and for whoever
//! asks to see the screen.
//!
//! A picture's command goes onto the pipe at the moment it is asked for, and its answer is
//! waited for in a task of its own. The browser makes the picture a moment later, of the page
//! as it is by then, and goes on with the commands behind it meanwhile (seen on Chromium 156:
//! a picture asked for ahead of a `fill` showed the filled field). So the picture as a call
//! ends costs the call nothing: nothing follows it, and the daemon picks it up after the
//! call's response has left. The picture as a call begins is the one the call before left,
//! when the screen is still as that call left it: that costs nothing, and it is the screen
//! the agent decided on. Otherwise one is taken and waited for before the first step,
//! [`BEFORE_WAIT`] at most; one that is not there by then is not kept, because it would no
//! longer be of the page before the call.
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
use tokio::task::AbortHandle;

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
    /// Ends the wait for the browser's answer; `None` when there never was one.
    asked: Option<AbortHandle>,
}

#[derive(Debug, Clone)]
enum Taking {
    Asked,
    There(Option<Arc<str>>),
}

impl Picture {
    fn there(picture: Option<String>) -> Self {
        let (_, taken) = watch::channel(Taking::There(picture.map(Arc::from)));
        Self { taken, asked: None }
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

    /// Whether the browser has made the picture already.
    pub(crate) fn is_there(&self) -> bool {
        matches!(&*self.taken.borrow(), Taking::There(Some(_)))
    }

    /// Waits until the browser has made the picture, `wait` at most. `false` when it is not
    /// there by then, or could not be taken; it is not waited for any longer.
    pub(crate) async fn there_within(&mut self, wait: Duration) -> bool {
        let there = self
            .taken
            .wait_for(|taking| matches!(taking, Taking::There(_)));
        let in_time = matches!(tokio::time::timeout(wait, there).await, Ok(Ok(_)));
        if !in_time && let Some(asked) = &self.asked {
            asked.abort();
        }
        self.is_there()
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
    let waits = tokio::spawn(async move {
        let picture = asked.await.map(Arc::from);
        // Nobody may be left to look at it.
        let _ = made.send(Taking::There(picture));
    });
    Picture {
        taken,
        asked: Some(waits.abort_handle()),
    }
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
        let (url, shot) = {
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
            let shot = allowed.map(|pictures| match left {
                Some(left)
                    if left.tab == id && left.stamp == tab.stamp && left.picture.is_there() =>
                {
                    left.picture
                }
                _ => take(cdp, tab.session.clone(), pictures),
            });
            (url, shot)
        };
        let shot = match shot {
            Ok(mut picture) => {
                if picture.there_within(BEFORE_WAIT).await {
                    Ok(picture)
                } else {
                    Err(Some(PictureSkipped::NotTaken))
                }
            }
            skipped => skipped,
        };
        (url, shot)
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
