//! Bounded public workflows. A call owns one driver turn, including all observations.
//! Nothing returned by this module exposes selectors, handles, frames or raw page text.
mod evidence;
mod fields;

use nb_api::{
    ApiError, CallId, ErrorCode, TabId, ToolName,
    site::{Input, Search, Site},
    tools::{ActArgs, ElementTarget, Observe, PageEvent, Step, TabOp},
};
use nb_plugin::{Package, Pinned};
use serde_json::{Value, json};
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
            ErrorCode::BotCheck => "blocked",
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
struct Previous {
    at: Instant,
    tab: TabId,
    query: String,
    digest: String,
    epoch: u64,
    revision: u64,
    evidence: Proof,
    candidates: BTreeMap<String, Row>,
    can_reuse: bool,
}
/// Owned by exactly one connection binding and generation.
#[derive(Default)]
pub struct Session {
    previous: BTreeMap<Site, Previous>,
    tabs: BTreeMap<Site, TabId>,
    detail_tab: Option<TabId>,
}
pub struct Request<'a> {
    pub call: &'a CallId,
    pub tool: ToolName,
    pub pin: &'a Pinned,
    pub cancel: &'a Cancel,
    pub authorize: &'a (dyn Fn() -> std::result::Result<(), &'static str> + Send + Sync),
}

pub(crate) struct Restriction<'a> {
    request: &'a Request<'a>,
    doc: u64,
    node: i64,
    top: u64,
    url: Option<&'a Url>,
    href: Option<&'a str>,
}
impl Restriction<'_> {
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
        let p = &self.request.pin.package;
        if let Some(form) = &step.form
            && (!form.action.is_empty()
                && ![p.search.origin.as_str(), step.facts.origin.as_str()]
                    .contains(&form.action_origin().as_str())
                || form.values.iter().any(|v| v.secret))
        {
            return Err(deny());
        }
        match (self.request.tool.detail(), step.action) {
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
    pub async fn public_action(
        &self,
        session: &mut Session,
        req: &Request<'_>,
        args: Input,
    ) -> Result<Value> {
        if req.tool.site() != Some(req.pin.package.id) || self.inner.options.pictures.is_some() {
            return Err(Failure("forbidden"));
        }
        let _turn = self.inner.enter(req.tool, req.cancel).await?;
        let flow = Flow {
            inner: &self.inner,
            request: req,
        };
        flow.authorized()?;
        let result = match args {
            Input::Search(s) if !req.tool.detail() => flow.search(session, s).await,
            Input::Detail(d) if req.tool.detail() => flow.detail(session, &d.item_id).await,
            _ => Err(Failure("forbidden")),
        };
        flow.authorized()?;
        result
    }
}
impl Flow<'_> {
    fn package(&self) -> &Package {
        &self.request.pin.package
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
        Page::new(self.inner, tab, cap)
    }

    /// Only read observations are retried. Never repeat input on timeout.
    async fn observe<T>(
        &self,
        tab: TabId,
        mut verify: impl FnMut(&Page) -> Result<T>,
    ) -> Result<(Page, T)> {
        let deadline = Instant::now() + self.inner.options.step_timeout;
        loop {
            let result = match self.inspect(tab).await {
                Ok(page) => verify(&page).map(|v| (page, v)),
                Err(e) => Err(e),
            };
            match result {
                Err(Failure("unverified_query" | "layout_changed" | "detail_mismatch"))
                    if Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                other => return other,
            }
        }
    }

    async fn act(
        &self,
        tab: TabId,
        element: Option<(&Page, usize)>,
        steps: impl FnOnce(Option<ElementTarget>) -> Vec<Step>,
    ) -> Result<Vec<TabId>> {
        self.authorized()?;
        let mut limit = Restriction {
            request: self.request,
            doc: 0,
            node: 0,
            top: 0,
            url: None,
            href: None,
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
                && let Some(address) = limit.href
            {
                page.check_link(self.package(), i, address)?;
            }
            let mut state = self.inner.lock();
            if state.tabs.get(&tab).is_none_or(|live| {
                live.stamp.doc != page.capture.stamp.doc || live.url() != page.top.url.as_str()
            }) {
                return Err(Failure("stale_result"));
            }
            Some(ElementTarget::Reference {
                reference: state.refs.issue(reference),
            })
        } else {
            None
        };
        let args = ActArgs {
            tab: Some(tab),
            steps: steps(target),
            until: None,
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
            return Err(e.into());
        }
        let data = response.data.ok_or(Failure("unavailable"))?;
        if data.bot_check.is_some() {
            return Err(Failure("blocked"));
        }
        let mut popups = Vec::new();
        for event in data.events {
            match event {
                PageEvent::Popup { tab, .. } => popups.push(tab),
                PageEvent::Blocked { .. } => return Err(Failure("origin_denied")),
                PageEvent::Download { .. } | PageEvent::FileChooser | PageEvent::Dialog { .. } => {
                    return Err(Failure("blocked"));
                }
                PageEvent::TabClosed { .. } => (),
            }
        }
        Ok(popups)
    }

    async fn home(&self, session: &mut Session) -> Result<TabId> {
        let p = self.package();
        let mut tab = self.inner.ready_tab(None, self.request.cancel).await?;
        if let Some(&opened) = session
            .tabs
            .get(&p.id)
            .filter(|id| self.inner.lock().tabs.contains_key(id))
        {
            tab = opened;
        } else if !session.tabs.is_empty() {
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
        session.tabs.insert(p.id, tab);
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

    async fn search(&self, session: &mut Session, args: Search) -> Result<Value> {
        let p = self.package();
        let prior = session.previous.remove(&p.id);
        if let Some(last) = &prior
            && last.can_reuse
            && self.same(last)
            && last.query == args.query
            && last.at.elapsed() < Duration::from_secs(60)
            && self.inner.lock().pick_tab(None).ok() == Some(last.tab)
        {
            let page = self.inspect(last.tab).await?;
            let current = page.listing(p, &args.query)?;
            if current.proof != last.evidence {
                return Err(Failure("unverified_query"));
            }
            return self.present(session, args, current, last.tab, Some(last.at));
        }
        self.close_detail(session).await?;
        let tab = self.home(session).await?;
        let (page, field) = self.observe(tab, |page| page.field(p)).await?;
        let popups = self
            .act(tab, Some((&page, field)), |target| {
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
            .await?;
        if !popups.is_empty() {
            return Err(Failure("origin_denied"));
        }
        let (_, listing) = self
            .observe(tab, |fresh| {
                if p.id == Site::Navershopping && fresh.top.number == page.top.number {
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
                Ok(current)
            })
            .await?;
        self.present(session, args, listing, tab, None)
    }

    fn present(
        &self,
        session: &mut Session,
        args: Search,
        listing: Listing,
        tab: TabId,
        reused: Option<Instant>,
    ) -> Result<Value> {
        let p = self.package();
        let mut candidates = BTreeMap::new();
        let mut items = Vec::new();
        for row in listing.rows.into_iter().take(args.limit) {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|_| Failure("unavailable"))?;
            let nonce = u128::from_be_bytes(bytes);
            let id = format!("{}{nonce:032x}", p.id.prefix());
            let mut item = json!({"item_id":id,"label":row.label});
            if p.id == Site::Navermap {
                item["category"] = json!(row.secondary);
            } else {
                item["seller"] = json!(row.secondary);
                item["price_krw"] = json!(row.price);
                item["shipping_krw"] = json!(row.shipping);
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
        let result = json!({"status":status,"verified_by":proof,"scope":"captured_rows","query":args.query,"ads_skipped":listing.proof.ads,"items":items});
        session.previous.insert(
            p.id,
            Previous {
                at: reused.unwrap_or_else(Instant::now),
                query: args.query,
                tab,
                digest: self.request.pin.digest.clone(),
                epoch: self.request.pin.epoch,
                revision: self.request.pin.revision,
                evidence: listing.proof,
                candidates,
                can_reuse: true,
            },
        );
        Ok(result)
    }
    fn same(&self, previous: &Previous) -> bool {
        previous.digest == self.request.pin.digest
            && previous.epoch == self.request.pin.epoch
            && previous.revision == self.request.pin.revision
    }

    async fn close_detail(&self, session: &mut Session) -> Result<()> {
        if let Some(tab) = session.detail_tab.take()
            && self.inner.lock().tabs.contains_key(&tab)
        {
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

    async fn detail(&self, session: &mut Session, id: &str) -> Result<Value> {
        let p = self.package();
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
        let page = self.inspect(tab).await?;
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
        let existing = self.inner.lock().tabs.keys().copied().collect::<Vec<_>>();
        let popups = self
            .act(tab, Some((&page, selected.target)), |target| {
                target
                    .map(|target| Step::Click { target })
                    .into_iter()
                    .collect()
            })
            .await?;
        let detail = match popups.as_slice() {
            [] => tab,
            [popup]
                if p.id == Site::Navershopping
                    && !existing.contains(popup)
                    && self
                        .inner
                        .lock()
                        .tabs
                        .get(popup)
                        .is_some_and(|t| t.opener == Some(tab)) =>
            {
                session.detail_tab = Some(*popup);
                *popup
            }
            _ => return Err(Failure("origin_denied")),
        };
        let (_, mut data) = self
            .observe(detail, |new| {
                if p.id == Site::Navershopping && new.top.number == page.top.number {
                    return Err(Failure("detail_mismatch"));
                }
                new.detail(p, &last.query, selected)
            })
            .await?;
        data["item_id"] = json!(id);
        Ok(data)
    }
}
