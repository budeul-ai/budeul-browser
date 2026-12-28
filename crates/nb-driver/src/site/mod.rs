//! Bounded plugin workflows. A call owns one driver turn, including all observations.
//! Nothing returned by this module exposes selectors, handles, frames or raw page text.
mod evidence;
mod fields;
mod list;
#[cfg(test)]
mod tests;
mod visit;
mod workflow;

use nb_api::{
    ApiError, CallId, ErrorCode, TabId, ToolName,
    site::{Binding, Input, Search, Site},
    tools::{ActArgs, ElementTarget, Observe, PageEvent, Step, TabOp, Until},
};
use nb_plugin::{Invocation, Manifest, Package, Pinned};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{collections::BTreeMap, time::Duration};
use tokio::time::Instant;
use url::Url;

use crate::{
    Action, Cancel, Driver, Inner, StepSite,
    snapshot::{Captured, binding},
};
use evidence::{Listing, Page, Proof};

type Result<T> = std::result::Result<T, Failure>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure(pub &'static str);
impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        tracing::info!(code=?error.code, "public site action refused");
        Self(match error.code {
            ErrorCode::Obscured => "obscured",
            ErrorCode::NotVisible => "not_visible",
            ErrorCode::Disabled => "disabled",
            ErrorCode::BotCheck => "page_check",
            ErrorCode::SecretField => "needs_user",
            ErrorCode::BlockedUrl => "origin_denied",
            ErrorCode::ApprovalRequired | ErrorCode::DeniedByPolicy | ErrorCode::Forbidden => {
                "forbidden"
            }
            ErrorCode::AmbiguousTarget => "ambiguous",
            ErrorCode::StaleRef | ErrorCode::UnknownRef | ErrorCode::PageChanged => "stale_result",
            ErrorCode::Cancelled | ErrorCode::HumanInControl | ErrorCode::Paused => "cancelled",
            ErrorCode::Timeout | ErrorCode::BrowserRestarted => "outcome_unknown",
            _ => "unavailable",
        })
    }
}

#[derive(Debug, Clone)]
struct Row {
    target: usize,
    identity: String,
    label: String,
    secondary: String,
    price: Option<u64>,
    shipping: Option<u64>,
}
/// A pending observation may have a verified partial result. Only the last
/// observation can supply it, so a navigation or later refusal invalidates it.
enum Observation<T> {
    Ready(T),
    Pending { on_timeout: Result<T> },
}
impl<T> Observation<T> {
    fn waiting_for_detail() -> Self {
        Self::Pending {
            on_timeout: Err(Failure("detail_mismatch")),
        }
    }
}

struct Previous {
    at: Instant,
    tab: TabId,
    query: String,
    digest: String,
    epoch: (u64, u64),
    revision: u64,
    evidence: Proof,
    candidates: BTreeMap<String, Row>,
    can_reuse: bool,
    expanded: bool,
}
/// Owned by exactly one connection binding and generation.
#[derive(Default)]
pub struct Session {
    previous: BTreeMap<Site, Previous>,
    tabs: BTreeMap<Site, PluginTab>,
    details: BTreeMap<Site, PluginTab>,
}

/// A tab belongs to the workspace. A plugin may reuse it only until another
/// caller navigates or edits it, or a person intervenes.
struct PluginTab {
    id: TabId,
    saved: Option<Ownership>,
}

#[derive(PartialEq, Eq)]
struct Ownership {
    document: u64,
    address: Box<str>,
    input: u64,
    people: crate::People,
    installation: String,
}

impl PluginTab {
    fn new(id: TabId) -> Self {
        Self { id, saved: None }
    }
}

pub struct Request<'a> {
    /// Storage follows the workspace's profile, never the plugin's name.
    pub visitor: bool,
    pub call: &'a CallId,
    pub tool: ToolName,
    pub pin: &'a Pinned,
    pub cancel: &'a Cancel,
    pub authorize: &'a (dyn Fn() -> std::result::Result<(), &'static str> + Send + Sync),
}

impl Request<'_> {
    fn places(&self) -> Option<&nb_plugin::VisitRules> {
        match &self.pin.manifest {
            Manifest::Search(p) => p.visit.as_ref(),
            Manifest::Workflow(_) => None,
        }
    }
    fn viewport_change(&self, prior: &Url, next: &str) -> bool {
        self.places()
            .is_some_and(|v| evidence::viewport_change(prior, next, &[&v.viewport_key]))
    }
}

struct Recheck<'a> {
    changed: AtomicBool,
    keys: Vec<&'a str>,
}

impl<'a> Recheck<'a> {
    fn new(rules: &'a nb_plugin::VisitRules, node: &crate::tree::Node) -> Self {
        let mut keys = vec![rules.viewport_key.as_str()];
        // An entry panel can finish updating the map's presentation URL
        // after rendering its menu tab. The child frame URL stays bound.
        if node.frame != 0 && node.role == "tab" && node.said() == rules.menu_tab {
            keys.push(&rules.panel_key);
        }
        Self {
            changed: AtomicBool::new(false),
            keys,
        }
    }
}

pub(crate) struct Restriction<'a> {
    request: &'a Request<'a>,
    doc: u64,
    node: i64,
    top: u64,
    url: Option<&'a Url>,
    href: Option<&'a str>,
    /// Only a refusal at the first pre-input check may ask for a fresh binding.
    moved: Option<&'a Recheck<'a>>,
}
impl Restriction<'_> {
    pub(crate) fn verifies_place(&self) -> bool {
        self.request.places().is_some()
    }
    pub(crate) fn before(&self, step: &StepSite) -> std::result::Result<(), ApiError> {
        let deny = || {
            ApiError::new(
                ErrorCode::Forbidden,
                "site action or target no longer authorized",
            )
        };
        (self.request.authorize)().map_err(|_| deny())?;
        if step.action == Action::Navigate && self.url.is_none() {
            return Ok(());
        }
        let target = step.target.as_ref().ok_or_else(deny)?;
        if let Some(moved) = self.moved
            && step.facts.step == 1
            && (matches!(step.action, Action::Click | Action::Fill)
                || (step.action == Action::PressEnter && !self.request.tool.detail()))
            && self.doc == target.document
            && self.node == target.node
            && self.top == step.document
            && target.download.is_none()
            && target.href.as_deref() == self.href
            && self
                .url
                .is_some_and(|url| evidence::viewport_change(url, &step.facts.url, &moved.keys))
        {
            moved.changed.store(true, Ordering::Relaxed);
            return Err(ApiError::new(
                ErrorCode::PageChanged,
                "map presentation changed before input",
            ));
        }
        if self.doc != target.document
            || self.node != target.node
            || step.document != self.top
            || self.url.map(Url::as_str) != Some(&step.facts.url)
            || target.download.is_some()
        {
            tracing::info!(
                same_frame_doc = self.doc == target.document,
                same_node = self.node == target.node,
                same_doc = step.document == self.top,
                same_url = self.url.map(Url::as_str) == Some(&step.facts.url),
                download = target.download.is_some(),
                "public site target changed"
            );
            return Err(deny());
        }
        let p = match &self.request.pin.manifest {
            Manifest::Search(p) => p,
            Manifest::Workflow(w) => {
                return if workflow::permitted(step, target, self.href, &w.permissions) {
                    Ok(())
                } else {
                    Err(deny())
                };
            }
        };
        if let Some(form) = &step.form
            && (!form.action.is_empty()
                && ![p.search.origin.as_str(), step.facts.origin.as_str()]
                    .contains(&form.action_origin().as_str())
                || form.values.iter().any(|v| v.secret))
        {
            return Err(deny());
        }
        match (self.request.tool.detail(), step.action) {
            (true, Action::Fill)
                if target.frames.is_empty()
                    && target.document == step.document
                    && target.href.is_none()
                    && self.url.is_some_and(|url| visit::can_fill(p, url, step)) =>
            {
                Ok(())
            }
            (false, Action::Fill | Action::PressEnter)
                if target.document == step.document && target.frames.is_empty() =>
            {
                Ok(())
            }
            (true, Action::Click) if target.href.as_deref() == self.href => Ok(()),
            _ => {
                tracing::info!(
                    same_href = target.href.as_deref() == self.href,
                    "public site action mismatch"
                );
                Err(deny())
            }
        }
    }
}

struct Flow<'a> {
    inner: &'a Inner,
    request: &'a Request<'a>,
}

impl Driver {
    pub async fn plugin_action(
        &self,
        session: &mut Session,
        req: &Request<'_>,
        args: Invocation,
    ) -> Result<Value> {
        if !req.pin.manifest.names().contains(&req.tool) {
            return Err(Failure("forbidden"));
        }
        let _turn = self.inner.enter(req.tool, req.cancel).await?;
        let flow = Flow {
            inner: &self.inner,
            request: req,
        };
        flow.authorized()?;
        flow.release_changed_tabs(session);
        if self.inner.options.native {
            self.inner.lock().begin_plugin(match &req.pin.manifest {
                Manifest::Search(package) => Some(package.binding()),
                Manifest::Workflow(_) => None,
            });
        }
        let result = match args {
            Invocation::Search(Input::Search(s)) if !req.tool.detail() => {
                flow.search(session, s).await
            }
            Invocation::Search(Input::Detail(d)) if req.tool.detail() => flow
                .detail(session, &d.item_id, false)
                .await
                .map(|(value, _)| value),
            Invocation::Search(Input::Visit(args)) if req.tool.detail() => {
                flow.visit(session, args).await
            }
            Invocation::Workflow { steps, .. } => flow.workflow(session, steps).await,
            Invocation::Search(_) => Err(Failure("forbidden")),
        };
        flow.authorized()?;
        flow.remember_tabs(session);
        result
    }
}

impl Flow<'_> {
    fn ownership(&self, id: TabId) -> Option<Ownership> {
        let people = self.inner.policy.people();
        let state = self.inner.lock();
        let tab = state.tabs.get(&id)?;
        let frame = tab.main_frame()?;
        if frame.pending || frame.refused || tab.dialog.is_some() {
            return None;
        }
        Some(Ownership {
            document: frame.doc,
            address: tab.url().into(),
            input: tab.stamp.input,
            people,
            installation: self.request.pin.installation.clone(),
        })
    }

    fn owns(&self, tab: &PluginTab) -> bool {
        if self.request.visitor {
            return self.inner.lock().tabs.contains_key(&tab.id);
        }
        tab.saved
            .as_ref()
            .is_some_and(|saved| self.same_owner(tab.id, saved))
    }

    fn same_owner(&self, tab: TabId, original: &Ownership) -> bool {
        let Some(now) = self.ownership(tab) else {
            return false;
        };
        if &now == original {
            return true;
        }
        self.request.tool.detail()
            && now.input == original.input
            && now.people == original.people
            && now.installation == original.installation
            && now.document == original.document
            && Url::parse(&original.address)
                .is_ok_and(|url| self.request.viewport_change(&url, &now.address))
    }

    fn release_changed_tabs(&self, session: &mut Session) {
        let site = self.request.pin.manifest.id();
        if session.tabs.get(&site).is_some_and(|tab| !self.owns(tab)) {
            session.tabs.remove(&site);
            session.previous.remove(&site);
        }
        if session
            .details
            .get(&site)
            .is_some_and(|tab| !self.owns(tab))
        {
            session.details.remove(&site);
        }
    }

    fn remember_tabs(&self, session: &mut Session) {
        if !self.request.visitor {
            let site = self.request.pin.manifest.id();
            for tabs in [&mut session.tabs, &mut session.details] {
                if let Some(tab) = tabs.get_mut(&site) {
                    tab.saved = self.ownership(tab.id);
                }
            }
        }
    }

    fn package(&self) -> Result<&Package> {
        match &self.request.pin.manifest {
            Manifest::Search(p) => Ok(p),
            Manifest::Workflow(_) => Err(Failure("forbidden")),
        }
    }
    fn authorized(&self) -> Result<()> {
        if let Some(e) = self.request.cancel.stopped().or_else(|| {
            self.inner
                .person_since(self.request.tool, self.request.cancel)
        }) {
            return Err(e.into());
        }
        (self.request.authorize)().map_err(Failure)
    }

    async fn inspect(&self, tab: TabId) -> Result<Page> {
        self.authorized()?;
        self.inner.ready_tab(Some(tab), self.request.cancel).await?;
        let cap = self
            .inner
            .capture_with_trust(
                tab,
                self.request.cancel,
                Instant::now() + Duration::from_secs(2),
                Duration::ZERO,
            )
            .await?;
        let Captured::Page(cap) = cap else {
            return Err(Failure("unverified_query"));
        };
        let manifest = &self.request.pin.manifest;
        let login = match manifest {
            Manifest::Search(p) => p.login_origins.as_slice(),
            Manifest::Workflow(_) => &[],
        };
        let page = Page::new(self.inner, tab, cap, self.request.visitor, login)?;
        if let Manifest::Workflow(w) = manifest {
            if page.top.url.as_str() == "about:blank" {
                return Err(Failure("unverified_query"));
            }
            if !w.permissions.allows(&page.top.url) {
                return Err(Failure("origin_denied"));
            }
        }
        Ok(page)
    }

    /// Repeat only reads. A definitive rejection (including `detail_mismatch`)
    /// stops immediately. Every sample checks the current document and grant.
    async fn observe<T>(
        &self,
        tab: TabId,
        verify: impl FnMut(&Page) -> Result<Observation<T>>,
    ) -> Result<(Page, T)> {
        self.observe_for(tab, self.inner.options.step_timeout, verify)
            .await
    }

    async fn observe_for<T>(
        &self,
        tab: TabId,
        limit: Duration,
        mut verify: impl FnMut(&Page) -> Result<Observation<T>>,
    ) -> Result<(Page, T)> {
        let started = Instant::now();
        let deadline = started + limit.min(self.inner.options.step_timeout);
        let visit = self.request.places().is_some();
        loop {
            let result = self
                .inspect(tab)
                .await
                .and_then(|page| verify(&page).map(|reading| (page, reading)));
            let now = Instant::now();
            match result {
                Ok((page, Observation::Ready(value))) => return Ok((page, value)),
                Ok((page, Observation::Pending { on_timeout })) if now >= deadline => {
                    return on_timeout.map(|v| (page, v));
                }
                Ok((_, Observation::Pending { .. })) => {}
                Err(Failure("unverified_query" | "layout_changed")) if now < deadline => {}
                Err(error) => return Err(error),
            }
            // Opening a menu or a route can update the existing panel
            // immediately. Keep the ordinary interval for prolonged waits.
            let ms = if visit && now.duration_since(started) < Duration::from_millis(450) {
                70
            } else {
                150
            };
            tokio::select! {
                () = self.request.cancel.cancelled() => return Err(self.request.cancel.error().into()),
                () = tokio::time::sleep_until(deadline.min(now + Duration::from_millis(ms))) => {}
            }
        }
    }

    async fn act(
        &self,
        tab: TabId,
        element: Option<(&Page, usize)>,
        steps: impl FnOnce(Option<ElementTarget>) -> Vec<Step>,
    ) -> Result<Vec<TabId>> {
        self.dispatch(tab, element, steps, None).await
    }

    async fn bound_action(
        &self,
        tab: TabId,
        page: &Page,
        i: usize,
        resolve: impl Fn(&Page) -> Result<Option<usize>>,
        steps: impl Fn(Option<ElementTarget>) -> Vec<Step>,
    ) -> Result<Vec<TabId>> {
        let Some(visit) = self.request.places() else {
            return self.act(tab, Some((page, i)), steps).await;
        };
        let deadline = Instant::now() + self.inner.options.step_timeout;
        let mut refreshed: Option<(Page, usize)> = None;
        let mut reads = 0;
        loop {
            let moved = Recheck::new(visit, &page.nodes()[i]);
            let target = refreshed
                .as_ref()
                .map_or((page, i), |(fresh, index)| (fresh, *index));
            let result = self.dispatch(tab, Some(target), &steps, Some(&moved)).await;
            // The flag can only be set before the first input. A timeout,
            // lost reply or even a refusal at step two cannot replay step one.
            if result != Err(Failure("stale_result"))
                || !moved.changed.load(Ordering::Relaxed)
                || reads >= 2
                || Instant::now() >= deadline
            {
                return result;
            }
            reads += 1;
            let binding = self
                .observe_for(
                    tab,
                    deadline.saturating_duration_since(Instant::now()),
                    |fresh| {
                        let index = page.rebind(i, fresh, &moved.keys, &resolve)?;
                        Ok(Observation::Ready(index))
                    },
                )
                .await?;
            if Instant::now() >= deadline {
                return Err(Failure("stale_result"));
            }
            refreshed = Some(binding);
        }
    }

    async fn dispatch(
        &self,
        tab: TabId,
        element: Option<(&Page, usize)>,
        steps: impl FnOnce(Option<ElementTarget>) -> Vec<Step>,
        moved: Option<&Recheck<'_>>,
    ) -> Result<Vec<TabId>> {
        self.authorized()?;
        let mut limit = Restriction {
            request: self.request,
            doc: 0,
            node: 0,
            top: 0,
            url: None,
            href: None,
            moved,
        };
        let target = if let Some((page, i)) = element {
            let tree = &page.capture.tree;
            let node = &tree.nodes[i];
            let reference = binding(tab, tree, node);
            limit.doc = reference.doc;
            limit.node = reference.node;
            limit.top = page.top.number;
            limit.url = Some(&page.top.url);
            limit.href = node.anchor.as_deref().or(node.href.as_deref());
            if self.request.tool.detail()
                && matches!(self.request.pin.manifest, Manifest::Search(_))
                && let Some(address) = limit.href
            {
                page.check_link(self.package()?, i, address)?;
            }
            let mut state = self.inner.lock();
            let live = state.tabs.get(&tab).ok_or(Failure("stale_result"))?;
            if live.stamp.input != page.capture.stamp.input {
                return Err(Failure("stale_result"));
            }
            if !live.stamp.same_structure(&page.capture.stamp)
                || live.url() != page.top.url.as_str()
            {
                if let Some(moved) = moved
                    && (page.top.url.as_str() == live.url()
                        || evidence::viewport_change(&page.top.url, live.url(), &moved.keys))
                {
                    moved.changed.store(true, Ordering::Relaxed);
                }
                return Err(Failure("stale_result"));
            }
            Some(ElementTarget::Reference {
                reference: state.refs.issue(reference),
            })
        } else {
            None
        };
        let steps = steps(target);
        // The map landing page has a separate, strict field readiness check.
        // Background tiles need not finish before we start looking for it.
        let until = match (&self.request.pin.manifest, steps.as_slice()) {
            (Manifest::Search(p), [Step::Goto { .. }]) if p.binding() == Binding::Places => {
                Some(Until {
                    load: Some(true),
                    role: None,
                    name: None,
                    text: None,
                    url: None,
                    gone: None,
                })
            }
            _ => None,
        };
        let args = ActArgs {
            tab: Some(tab),
            steps,
            until,
            observe: Observe::None,
            max_chars: None,
            approval: None,
        };
        let (response, _) = self
            .inner
            .act_held(self.request.call, &args, self.request.cancel, Some(&limit))
            .await;
        self.authorized()?;
        if let Some(e) = response.error {
            if e.code == ErrorCode::ApprovalRequired {
                return Err(Failure("approval_required"));
            }
            return Err(e.into());
        }
        let data = response.data.ok_or(Failure("unavailable"))?;
        if data.bot_check.is_some() {
            return Err(Failure("page_check"));
        }
        let mut popups = Vec::new();
        for event in data.events {
            match event {
                PageEvent::Popup { tab, .. } => popups.push(tab),
                PageEvent::Blocked { .. } => return Err(Failure("origin_denied")),
                PageEvent::Download { .. } => return Err(Failure("download")),
                PageEvent::FileChooser => return Err(Failure("file_chooser")),
                PageEvent::Dialog { .. } => return Err(Failure("dialog")),
                PageEvent::TabClosed { .. } => (),
            }
        }
        Ok(popups)
    }

    async fn tab(&self, session: &mut Session) -> Result<TabId> {
        let id = self.request.pin.manifest.id();
        let mut tab = self.inner.ready_tab(None, self.request.cancel).await?;
        if let Some(opened) = session.tabs.get(&id).filter(|opened| self.owns(opened)) {
            tab = opened.id;
        } else if !session.tabs.is_empty() || !self.request.visitor {
            let old = self.inner.lock().tabs.keys().copied().collect::<Vec<_>>();
            self.act(tab, None, |_| {
                vec![Step::Tab {
                    op: TabOp::New,
                    id: None,
                    url: None,
                }]
            })
            .await?;
            tab = self.inner.ready_tab(None, self.request.cancel).await?;
            if old.contains(&tab) {
                return Err(Failure("unavailable"));
            }
        }
        session.tabs.insert(id, PluginTab::new(tab));
        Ok(tab)
    }

    async fn home(&self, session: &mut Session) -> Result<TabId> {
        let p = self.package()?;
        let tab = self.tab(session).await?;
        let popups = self
            .act(tab, None, |_| {
                vec![Step::Goto {
                    url: p.start.clone(),
                }]
            })
            .await?;
        if !popups.is_empty() {
            return Err(Failure("origin_denied"));
        }
        Ok(tab)
    }

    async fn landing(
        &self,
        tab: TabId,
        stable: bool,
        locate: impl Fn(&Page) -> Result<usize>,
    ) -> Result<(Page, usize)> {
        let mut landing = None;
        self.observe(tab, |page| {
            let field = locate(page)?;
            if stable {
                // Maps may replace the initial URL as soon as the map is
                // centred. Re-read before filling, never resubmit.
                let key = (page.top.clone(), page.nodes()[field].backend);
                if landing.as_ref() != Some(&key) {
                    landing = Some(key);
                    return Err(Failure("unverified_query"));
                }
            }
            Ok(Observation::Ready(field))
        })
        .await
    }

    async fn search(&self, session: &mut Session, args: Search) -> Result<Value> {
        let p = self.package()?;
        let prior = session.previous.remove(&p.id);
        if let Some(last) = &prior
            && last.can_reuse
            && self.same(last)
            && last.query == args.query
            && last.at.elapsed() < Duration::from_secs(60)
            && self.inner.lock().pick_tab(None).ok() == Some(last.tab)
        {
            let page = self.inspect(last.tab).await?;
            let mut current = page.listing(p, &args.query)?;
            if current.proof != last.evidence {
                return Err(Failure("unverified_query"));
            }
            if p.search.scroll_limit.is_some() {
                list::remove_ambiguous(&mut current);
                if !last.expanded
                    && current
                        .rows
                        .iter()
                        .filter(|row| list::matches(row, &args))
                        .count()
                        < args.limit
                {
                    let (list, scan) = self.expand_list(last.tab, page, current, &args).await?;
                    return self.present(session, args, list, last.tab, Some(last), scan);
                }
            }
            return self.present(
                session,
                args,
                current,
                last.tab,
                Some(last),
                list::Scan::reused(),
            );
        }
        self.close_detail(session).await?;
        let tab = self.home(session).await?;
        let (page, field) = self
            .landing(tab, p.visit.is_some(), |page| page.field(p))
            .await?;
        let popups = if p.visit.is_some() {
            self.submit_place_search(tab, &page, field, &args.query)
                .await?
        } else {
            self.act(tab, Some((&page, field)), |target| {
                let Some(target) = target else {
                    return Vec::new();
                };
                vec![
                    Step::Fill {
                        target,
                        text: args.query.clone(),
                    },
                    Step::Press {
                        key: "Enter".to_owned(),
                    },
                ]
            })
            .await?
        };
        if !popups.is_empty() {
            return Err(Failure("origin_denied"));
        }
        let mut places = evidence::PlaceListReady::default();
        let (page, listing) = self
            .observe(tab, |fresh| {
                if p.binding() == Binding::Products && fresh.top.number == page.top.number {
                    return Err(Failure("unverified_query"));
                }
                let current = fresh.listing(p, &args.query)?;
                if page
                    .capture
                    .tree
                    .frames
                    .iter()
                    .any(|f| f.doc == current.proof.list.number)
                    || prior
                        .as_ref()
                        .is_some_and(|old| old.evidence.list.number == current.proof.list.number)
                {
                    return Err(Failure("unverified_query"));
                }
                if p.visit.is_some() {
                    return Ok(places.sample(current, args.limit));
                }
                Ok(Observation::Ready(current))
            })
            .await?;
        let (listing, scan) = self.expand_list(tab, page, listing, &args).await?;
        self.present(session, args, listing, tab, None, scan)
    }

    fn present(
        &self,
        session: &mut Session,
        args: Search,
        listing: Listing,
        tab: TabId,
        reused: Option<&Previous>,
        scan: list::Scan,
    ) -> Result<Value> {
        let p = self.package()?;
        let mut candidates = BTreeMap::new();
        let mut items = Vec::new();
        let observed = listing.rows.len();
        for row in listing
            .rows
            .into_iter()
            .filter(|row| list::matches(row, &args))
            .take(args.limit)
        {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|_| Failure("unavailable"))?;
            let nonce = u128::from_be_bytes(bytes);
            let id = format!("{}{nonce:032x}", p.binding().prefix());
            let mut item = json!({"item_id":id,"label":row.label});
            match p.binding() {
                Binding::Places => item["category"] = json!(row.secondary),
                Binding::Products => {
                    item["seller"] = json!(row.secondary);
                    item["price_krw"] = json!(row.price);
                    item["shipping_krw"] = json!(row.shipping);
                }
            }
            items.push(item);
            candidates.insert(id, row);
        }
        let status = if listing.empty {
            "empty"
        } else if items.len() < args.limit {
            "partial"
        } else {
            "ok"
        };
        let proof = if reused.is_some() {
            "verified_same_document"
        } else {
            &p.search.binding
        };
        let mut result = json!({"status":status,"verified_by":proof,"scope":"captured_rows","query":args.query,"ads_skipped":listing.proof.ads,"items":items});
        if p.search.scroll_limit.is_some() {
            result["scan"] = scan.summary(observed);
        }
        if p.binding() == Binding::Places && candidates.len() > 1 {
            result["category_counts"] = category_counts(candidates.values());
        }
        session.previous.insert(
            p.id,
            Previous {
                at: reused.map_or_else(Instant::now, |old| old.at),
                query: args.query,
                tab,
                digest: self.request.pin.digest.clone(),
                epoch: self.request.pin.epoch_for(p.id.action(false)),
                revision: self.request.pin.revision,
                evidence: listing.proof,
                candidates,
                can_reuse: true,
                expanded: reused.is_some_and(|old| old.expanded) || scan.scrolls > 0,
            },
        );
        Ok(result)
    }
    fn same(&self, previous: &Previous) -> bool {
        previous.digest == self.request.pin.digest
            && previous.epoch
                == self
                    .request
                    .pin
                    .epoch_for(self.request.pin.manifest.id().action(false))
            && previous.revision == self.request.pin.revision
    }

    async fn close_detail(&self, session: &mut Session) -> Result<()> {
        if let Some(detail) = session.details.remove(&self.request.pin.manifest.id())
            && self.owns(&detail)
        {
            let tab = detail.id;
            self.act(tab, None, |_| {
                vec![Step::Tab {
                    op: TabOp::Close,
                    id: Some(tab),
                    url: None,
                }]
            })
            .await?;
        }
        Ok(())
    }

    async fn detail_source(&self, binding: Binding, tab: TabId) -> Result<Page> {
        if binding != Binding::Places {
            return self.inspect(tab).await;
        }
        // A redraw is recoverable, but a navigation, input or handoff
        // during that wait must not retarget a previously issued candidate.
        let original = self.ownership(tab).ok_or(Failure("stale_result"))?;
        let (page, ()) = self
            .observe(tab, |_| {
                if !self.same_owner(tab, &original) {
                    return Err(Failure("stale_result"));
                }
                Ok(Observation::Ready(()))
            })
            .await?;
        Ok(page)
    }

    fn select_candidate(p: &Package, last: &Previous, page: &Page, row: &Row) -> Result<Row> {
        let current = page.listing(p, &last.query).map_err(|e| match e.0 {
            "layout_changed" | "unverified_query" => Failure("stale_result"),
            _ => e,
        })?;
        if current.proof.top.number != last.evidence.top.number
            || current.proof.list != last.evidence.list
        {
            return Err(Failure("stale_result"));
        }
        let mut matching = current
            .rows
            .iter()
            .filter(|candidate| candidate.identity == row.identity);
        let selected = matching.next().ok_or(Failure("stale_result"))?;
        if matching.next().is_some() {
            return Err(Failure("ambiguous"));
        }
        if selected.label != row.label || selected.secondary != row.secondary {
            return Err(Failure("stale_result"));
        }
        Ok(selected.clone())
    }

    async fn read_detail(
        &self,
        tab: TabId,
        source: &Page,
        query: &str,
        selected: &Row,
        menu: bool,
    ) -> Result<(Page, Value)> {
        let p = self.package()?;
        let mut ready = visit::MenuReady::default();
        let mut incomplete = None;
        self.observe(tab, |page| {
            if p.binding() == Binding::Products
                && (page.top.number == source.top.number || page.top.url.as_str() == "about:blank")
            {
                return Ok(Observation::waiting_for_detail());
            }
            let observed = page.detail(p, query, selected)?;
            if menu {
                if !matches!(observed, Observation::Ready(_)) {
                    ready = visit::MenuReady::default();
                } else if !ready.sample(page, p, self.inner.options.step_timeout)? {
                    return Ok(Observation::waiting_for_detail());
                }
            }
            // A store's header often precedes its address or hours. Wait
            // only for absent fields. Never combine two samples or click again.
            if p.visit.is_some()
                && let Observation::Ready(ref data) = observed
            {
                let missing = data["address"].is_null() || data["hours"].is_null();
                if missing || incomplete.is_some() {
                    let panel = p
                        .detail
                        .frame_title
                        .as_deref()
                        .ok_or(Failure("layout_changed"))?;
                    let (_, frame) = page.panel(panel, &p.detail.origins)?;
                    let (doc, entry, since) = incomplete
                        .get_or_insert_with(|| (page.top.number, frame.clone(), Instant::now()));
                    if *doc != page.top.number || entry != frame {
                        return Err(Failure("detail_mismatch"));
                    }
                    if missing && since.elapsed() < Duration::from_secs(1) {
                        return Ok(Observation::Pending {
                            on_timeout: Ok(data.clone()),
                        });
                    }
                }
            }
            Ok(observed)
        })
        .await
    }

    async fn detail(
        &self,
        session: &mut Session,
        id: &str,
        menu: bool,
    ) -> Result<(Value, Option<String>)> {
        let p = self.package()?;
        let last = session.previous.get(&p.id).ok_or(Failure("stale_result"))?;
        if !self.same(last)
            || last.at.elapsed() >= Duration::from_secs(300)
            || !last.candidates.contains_key(id)
        {
            return Err(Failure("stale_result"));
        }
        self.close_detail(session).await?;
        let last = session
            .previous
            .get_mut(&p.id)
            .ok_or(Failure("stale_result"))?;
        last.can_reuse = false;
        let tab = last.tab;
        let row = last.candidates.get(id).ok_or(Failure("stale_result"))?;
        // Retry only the capture, never the listing decision or the click.
        let page = self.detail_source(p.binding(), tab).await?;
        if last.at.elapsed() >= Duration::from_secs(300) {
            return Err(Failure("stale_result"));
        }
        let (page, selected) = self.reveal_candidate(tab, page, last, row).await?;
        let existing = self.inner.lock().tabs.keys().copied().collect::<Vec<_>>();
        let popups = self
            .bound_action(
                tab,
                &page,
                selected.target,
                |fresh| Ok(Some(Self::select_candidate(p, last, fresh, row)?.target)),
                |target| {
                    target
                        .map(|target| Step::Click { target })
                        .into_iter()
                        .collect()
                },
            )
            .await?;
        let detail = match popups.as_slice() {
            [] => tab,
            [popup]
                if p.binding() == Binding::Products
                    && !existing.contains(popup)
                    && self
                        .inner
                        .lock()
                        .tabs
                        .get(popup)
                        .is_some_and(|t| t.opener == Some(tab)) =>
            {
                session.details.insert(p.id, PluginTab::new(*popup));
                // A background store tab may render just the title and defer
                // the selling panel until visible. Focus only this click's popup.
                let extra = self
                    .act(tab, None, |_| {
                        vec![Step::Tab {
                            op: TabOp::Focus,
                            id: Some(*popup),
                            url: None,
                        }]
                    })
                    .await?;
                if !extra.is_empty() {
                    return Err(Failure("origin_denied"));
                }
                *popup
            }
            _ => return Err(Failure("origin_denied")),
        };
        let (verified_page, mut data) = self
            .read_detail(detail, &page, &last.query, &selected, menu)
            .await?;
        let place = if p.visit.is_some() {
            let key = verified_page
                .place_id(p, &last.query)
                .ok_or(Failure("detail_mismatch"))?
                .to_owned();
            if menu {
                self.add_menu(
                    detail,
                    &verified_page,
                    &last.query,
                    &selected,
                    &key,
                    &mut data,
                )
                .await?;
            }
            Some(key)
        } else {
            None
        };
        data["item_id"] = json!(id);
        Ok((data, place))
    }
}

/// Count only issued candidates, so a limit or a partial list cannot leak
/// hidden rows. A category is untrusted text, never a field name.
fn category_counts<'a>(rows: impl Iterator<Item = &'a Row>) -> Value {
    let mut counts = BTreeMap::new();
    for row in rows {
        *counts.entry(&row.secondary).or_insert(0_usize) += 1;
    }
    Value::Array(
        counts
            .into_iter()
            .map(|(category, count)| json!({"category":category,"count":count}))
            .collect(),
    )
}
