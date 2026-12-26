//! Policy for the last implicit observation. The dispatcher owns the
//! evidence. The settle loop owns deadlines, navigation errors and cancellation.

use std::time::Duration;
use tokio::time::Instant;

use super::{
    Begun, End, QUIET, QUIET_AFTER_NAVIGATION, QUIET_BETWEEN, QUIET_LIMIT, RESPONSE_GRACE,
};
use crate::model::{Commit, Tab};
use crate::wait::Check;

const INITIAL_PAGE_QUIET: Duration = Duration::from_millis(40);
const TOGGLE_QUIET: Duration = Duration::from_millis(20);

fn static_for_step(tab: &Tab, begun: Begun) -> bool {
    tab.frames.len() == 1
        && tab.last_data_request.is_none_or(|at| at < begun.at)
        && tab.route_started.is_none_or(|at| at < begun.at)
        && tab
            .main_frame()
            .and_then(|frame| frame.observer)
            .is_some_and(|o| o.static_page)
}

pub(super) fn native_response(tab: &Tab, begun: Begun) -> bool {
    tab.native_toggles != begun.native_toggles && static_for_step(tab, begun)
}

/// Earliest acceptable first answer on the existing page. Content quiet,
/// loading indicators, in-flight requests and the hard limit apply separately.
fn first_answer(
    tab: &Tab,
    begun: Begun,
    route: Option<Instant>,
    wait_for_answer: bool,
    content: bool,
    plain: bool,
) -> Instant {
    let mut earliest = begun.at;
    if wait_for_answer
        && tab.frames.values().any(|frame| {
            frame
                .observer
                .and_then(|o| o.disabled_since)
                .is_some_and(|at| at >= begun.at)
        })
    {
        earliest = earliest.max(begun.at + QUIET_AFTER_NAVIGATION);
    }
    if let Some(route) = route {
        // A synchronous status and a route can arrive in either order.
        // Earlier content (or content in another frame) cannot satisfy a
        // new route. Preserve the full grace period in that case.
        let panel = tab.main_frame().and_then(|f| f.observer?.last_content);
        if let Some(at) = panel.filter(|&at| content && at >= route) {
            return if at < route + QUIET_BETWEEN {
                earliest.max(route + QUIET_AFTER_NAVIGATION)
            } else {
                earliest
            };
        }
    } else if content {
        return earliest;
    }
    // A label from before a route does not satisfy the route.
    let first = if plain && route.is_none_or(|at| tab.plain_at >= at) {
        tab.plain_at + QUIET
    } else if wait_for_answer || route.is_some() {
        route.unwrap_or(begun.at) + RESPONSE_GRACE
    } else {
        begun.at + QUIET
    };
    earliest.max(first)
}

/// When the next observation can show a result without waiting for decorative activity.
/// Navigation/URL-policy failures, pending commits and dialogs are checked by the caller.
pub(super) fn observable(
    tab: &Tab,
    begun: Begun,
    nav: Option<&Commit>,
    wait_for_answer: bool,
    no_events: bool,
) -> Check<End> {
    let now = Instant::now();
    let fresh_document = nav.is_some_and(|commit| !commit.within);
    let busy_ui = tab.frames.values().any(|frame| {
        frame
            .observer
            .is_some_and(|observer| observer.loading || observer.checking)
    });
    let normal_window = if fresh_document {
        QUIET_AFTER_NAVIGATION
    } else {
        QUIET
    };
    let plain = tab.plain_updates != begun.plain;
    let toggle = nav.is_none() && no_events && !busy_ui && native_response(tab, begun);
    let content = tab.content_updates != begun.content || toggle;
    let window = if fresh_document && no_events && static_for_step(tab, begun) {
        INITIAL_PAGE_QUIET
    } else if fresh_document {
        QUIET_AFTER_NAVIGATION
    } else if toggle {
        TOGGLE_QUIET
    } else {
        QUIET_BETWEEN
    };
    let mut ready_at = tab.read_activity + window;
    if fresh_document {
        if plain {
            ready_at = ready_at.max(tab.plain_at + window);
        }
        if !tab.loaded() || busy_ui {
            return Check::Later;
        }
    } else {
        let limit = begun.at + QUIET_LIMIT;
        if now >= limit {
            return Check::Done(End::Busy);
        }
        if busy_ui {
            return Check::At(limit);
        }
        let route = tab
            .route_started
            .filter(|_| nav.is_some_and(|commit| commit.within));
        ready_at = ready_at.max(first_answer(
            tab,
            begun,
            route,
            wait_for_answer,
            content,
            plain,
        ));
    }
    // Only the transition observed during this action can extend its first read. A
    // subsequent action on the same static text gets its usual observation timing.
    let region_message = tab
        .frames
        .values()
        .filter_map(|frame| frame.observer?.region_message)
        .filter(|window| window.since >= begun.at)
        .max_by_key(|window| window.until);
    if let Some(window) = region_message {
        ready_at = ready_at.max(window.until);
    }
    if let Some(unknown) = tab.unclassified_at.filter(|at| *at >= begun.at) {
        // Wait the ordinary window from the uncertain report itself. A classified
        // hidden tick arriving later cannot move this fallback deadline forward.
        ready_at = ready_at.max(unknown + normal_window);
    }
    if let Some(at) = tab.requests_until(now, ready_at) {
        return Check::At(if fresh_document {
            at
        } else {
            at.min(begun.at + QUIET_LIMIT)
        });
    }
    if region_message.is_none()
        && (!wait_for_answer || content || plain || fresh_document)
        && tab.busy_until(now, normal_window).is_none()
    {
        Check::Done(End::Quiet)
    } else {
        Check::Done(End::Observable)
    }
}
